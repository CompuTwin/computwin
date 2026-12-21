//! Shared, fail-closed physical connector-route validation.
//!
//! This module owns the domain traversal used by native viewer state, WASM
//! pipeline construction, and detail builders. Correctness is based on typed
//! connector IDs, authored panel wiring, connector mate pairs, and exact lane
//! metadata; display names and cable-name prefixes are never interpreted.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use anyhow::Context;
use fabric_model::breakout::ConnectorSpec;
use fabric_model::cable_assembly::AssemblyHop;
use fabric_model::cable_geometry::exact_authored_pair_length;
use fabric_model::connector_id::{panel_face as panel_connector_id, ConnectorId, PanelSide};
use fabric_model::materialized::MvCable;
use fabric_model::schema::{NodeKind, WiringPattern, WiringPatternStructured};
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyIndex,
    MaterializeDefaults, MaterializedView, PartSpec, PatchPanelDef, PositionDef, SwitchDef,
};

#[cfg(test)]
use crate::detail::DiagnosticConnectorProfileSource;
use crate::detail::{
    ConnectorIndex, ConnectorPortRef, DiagnosticConnectorIndex, DiagnosticRenderingContext,
    NoCheckedConnectorProfileCommitment,
};

/// Exact semantic role of one cable segment in a complete physical route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalCableRole {
    PatchSrc,
    Trunk,
    PatchDst,
    Direct,
    /// Endpoint-to-panel cable without authoritative logical direction.
    Patch,
}

impl PhysicalCableRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PatchSrc => "patch_src",
            Self::Trunk => "trunk",
            Self::PatchDst => "patch_dst",
            Self::Direct => "direct",
            Self::Patch => "patch",
        }
    }
}

/// Borrowed evidence for one cable segment in a fully validated physical route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidatedPhysicalCableSegment<'a> {
    /// Dense source-local ordinal of the exact mate-key identity.
    pub cable_ordinal: u32,
    pub mate_key: &'a str,
    pub role: PhysicalCableRole,
    /// Exact authored stock length when present and well-formed. Reach is
    /// derived separately by `fabric_model::cable_reach` (RT-ARCH-754).
    pub length: Option<fabric_model::Length>,
    /// The connector profile of the cable end the route enters and of the end it leaves, and the
    /// lane ordinal the route occupies on each (RT-ARCH-817: the optical polarity check names the
    /// positions of the lane at each end). `lane_evidenced` is false for a face that is not lane
    /// granular: its lane ordinal is 0 whatever the connector holds.
    pub connector_type_in: &'a str,
    pub connector_type_out: &'a str,
    pub lane_in: u32,
    pub lane_out: u32,
    pub lane_evidenced: bool,
}

/// Borrowed cable-only view of one fully validated logical physical route.
///
/// This preserves the engine-owned route boundary without exposing its owned
/// diagnostic representation. The view and its segments are valid only for
/// the duration of the visitor callback.
#[derive(Debug, Clone, Copy)]
pub struct ValidatedPhysicalRouteView<'a> {
    route: &'a TracedRoute<'a, 'a>,
}

impl<'a> ValidatedPhysicalRouteView<'a> {
    /// Iterate exact cable facts in authored source-to-destination route order.
    pub fn cable_segments(self) -> impl Iterator<Item = ValidatedPhysicalCableSegment<'a>> + 'a {
        self.route.cable_segments()
    }

    /// Iterate every cable and every panel crossing of the route in order (RT-ARCH-817: the
    /// optical loss budget sums both along one lane link).
    pub fn steps(self) -> impl Iterator<Item = ValidatedPhysicalRouteStep<'a>> + 'a {
        self.route.route_steps()
    }
}

/// One step of a validated route, borrowed from the fabric.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidatedPhysicalRouteStep<'a> {
    Cable(ValidatedPhysicalCableSegment<'a>),
    /// A crossing of a panel: its identity and the connector profile of each face.
    PanelCross {
        panel_id: &'a str,
        front_connector_type: &'a str,
        back_connector_type: &'a str,
        /// The lane ordinal the route occupies on the face it enters and on the face it leaves.
        lane_in: u32,
        lane_out: u32,
        /// Whether the route enters on the front face (and leaves on the back).
        entered_front: bool,
    },
}

/// Authored binary map evidence in the actual traversal direction.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BinaryCableTraversal {
    pub from_lane: u32,
    pub to_lane: u32,
    pub from_positions: [u16; 2],
    pub to_positions: [u16; 2],
}

/// One traced step of an endpoint-to-endpoint physical route.
#[derive(Debug, Clone, PartialEq)]
pub enum PhysicalRouteSegment {
    Cable {
        mate_key: String,
        /// Dense source-local ordinal of the validated exact mate-key group.
        cable_ordinal: u32,
        role: PhysicalCableRole,
        connector_a: ConnectorId,
        connector_b: ConnectorId,
        strand_count: u16,
        position_map: Option<BinaryCableTraversal>,
        length: Option<fabric_model::Length>,
        connector_type: String,
        medium: CableMedium,
    },
    /// One crossing through a panel. `connector_a`/`connector_b` and
    /// `lane_ordinal`/`mapped_lane_ordinal` record the traversal direction;
    /// `front` and `back` are the direction-independent, side-labeled
    /// crossing metadata (`PANEL_CROSS_FORMAT`, RT-ARCH-106). Neither face
    /// is derived from the other or from an adjacent cable's strand count.
    PanelCross {
        panel_id: String,
        connector_a: ConnectorId,
        connector_b: ConnectorId,
        lane_ordinal: u32,
        mapped_lane_ordinal: u32,
        front: PanelCrossFace,
        back: PanelCrossFace,
        medium: CableMedium,
    },
}

/// Format of the side-labeled panel-crossing representation: each crossing
/// records a `front` and a `back` face, never one `connector_type` and
/// `strand_count` copied from whichever cable entered the panel first.
pub const PANEL_CROSS_FORMAT: &str = "computwin.panel-cross/v1";

/// Accept only [`PANEL_CROSS_FORMAT`]; any other token is rejected with the common
/// format message.
pub fn require_panel_cross_format(value: &str) -> anyhow::Result<()> {
    fabric_model::format_id::admit_format("panel-cross", value, PANEL_CROSS_FORMAT)
        .map_err(anyhow::Error::msg)
}

/// Exact metadata for one face of a panel crossing (RT-ARCH-106).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelCrossFace {
    /// Exact connector occupying this face position.
    pub connector: ConnectorId,
    /// Zero-based position on this face.
    pub position: u32,
    /// Connector profile of this face, checked against the panel's
    /// effective declaration for this side.
    pub connector_type: String,
    /// Declared position capacity of this face of the panel.
    pub position_capacity: u32,
    /// Exact active-pair count of this face's connector profile.
    pub active_pairs: u32,
    /// Active-pair lane ordinal on this face.
    pub lane_ordinal: u32,
}

impl PhysicalRouteSegment {
    pub fn mate_key(&self) -> Option<&str> {
        match self {
            Self::Cable { mate_key, .. } => Some(mate_key),
            Self::PanelCross { .. } => None,
        }
    }

    pub fn cable_role(&self) -> Option<PhysicalCableRole> {
        match self {
            Self::Cable { role, .. } => Some(*role),
            Self::PanelCross { .. } => None,
        }
    }

    /// Direction-independent identity of a panel crossing: the panel and
    /// its exact front and back faces. Forward and reverse traces of the
    /// same physical crossing return equal values.
    pub fn panel_cross_faces(&self) -> Option<(&str, &PanelCrossFace, &PanelCrossFace)> {
        match self {
            Self::Cable { .. } => None,
            Self::PanelCross {
                panel_id,
                front,
                back,
                ..
            } => Some((panel_id, front, back)),
        }
    }
}

/// Build the exact one-to-one projection from internal physical mate keys to
/// operator-facing materialized cable IDs.
///
/// Physical traversal uses mate keys because they join connector faces. Public
/// APIs must use the materialized cable ID. Missing, empty, or duplicate
/// identities are artifact corruption, not an opportunity to expose the
/// internal key as a fallback ID.
pub fn exact_materialized_cable_ids_by_mate_key(
    mv: &MaterializedView,
) -> anyhow::Result<HashMap<&str, &str>> {
    validate_unique_materialized_public_ids(&mv.cables)?;
    let mut by_mate_key = HashMap::with_capacity(mv.cables.len());
    for (index, cable) in mv.cables.iter().enumerate() {
        anyhow::ensure!(
            !cable.mate_key.is_empty(),
            "materialized cable at index {} has an empty mate-key identity",
            index
        );
        anyhow::ensure!(
            !cable.id.is_empty(),
            "materialized cable '{}' has an empty public cable identity",
            cable.mate_key
        );
        if let Some(previous) = by_mate_key.insert(cable.mate_key.as_str(), cable.id.as_str()) {
            anyhow::bail!(
                "duplicate materialized mate-key identity '{}' maps to public cable IDs '{}' and '{}'",
                cable.mate_key,
                previous,
                cable.id
            );
        }
    }
    Ok(by_mate_key)
}

fn validate_unique_materialized_public_ids(cables: &[MvCable]) -> anyhow::Result<()> {
    let mut public_ids = HashSet::with_capacity(cables.len());
    for cable in cables {
        anyhow::ensure!(
            public_ids.insert(cable.id.as_str()),
            "duplicate materialized public cable identity '{}'",
            cable.id
        );
    }
    Ok(())
}

/// A complete physical path terminating at an exact logical endpoint.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicalRoute {
    pub start_port: Option<String>,
    pub end_port: String,
    pub strands: u16,
    pub medium: CableMedium,
    pub first_mate_key: String,
    pub segments: Vec<PhysicalRouteSegment>,
}

/// A route traced from unversioned connector spellings for diagnostic use.
///
/// The route is intentionally wrapped so callers cannot mistake a
/// current-process catalog interpretation for checked profile authority.
#[derive(Debug)]
pub struct DiagnosticPhysicalRoute {
    route: PhysicalRoute,
    profile_status: NoCheckedConnectorProfileCommitment,
}

impl DiagnosticPhysicalRoute {
    /// Report why this route cannot serve as checked connector-profile proof.
    pub const fn connector_profile_status(&self) -> NoCheckedConnectorProfileCommitment {
        self.profile_status
    }

    /// Access route data solely for diagnostic rendering.
    pub const fn route_for_diagnostic_rendering(&self) -> &PhysicalRoute {
        &self.route
    }

    /// Consume the marker-bearing wrapper for diagnostic rendering.
    pub fn into_route_for_diagnostic_rendering(self) -> PhysicalRoute {
        self.route
    }
}

/// Authored logical connection context attached to route failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalConnectionPath {
    pub source_port: String,
    pub target_port: String,
}

/// Typed reason a connector route could not be structurally traced to completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhysicalRouteFailure {
    DiagnosticConnectionOutOfRange {
        connection_index: usize,
        connection_count: usize,
    },
    MissingPanelWiring,
    InvalidPanelWiring {
        detail: String,
    },
    ConnectorIndex {
        detail: String,
    },
    MissingMateKey,
    InvalidNvlinkRefinement {
        detail: String,
    },
    InvalidAuthoredCableMembership {
        detail: String,
    },
    InvalidMaterializedCableEvidence {
        detail: String,
    },
    InvalidCableLength {
        detail: String,
    },
    MissingSourceConnector {
        port: String,
    },
    MissingIndexedConnector,
    MissingMateCable,
    MissingMatePeer {
        peer_connector_id: String,
    },
    MissingCableMedium,
    MissingPanel,
    MissingOppositeFace {
        expected_connector_id: ConnectorId,
    },
    InvalidLaneMapping {
        detail: String,
    },
    InvalidLaneCount {
        lane_count: u32,
    },
    LaneOutOfRange {
        lane_count: u32,
    },
    MissingLaneFaceEvidence,
    MissingActivePairProfile {
        connector_type: String,
    },
    LaneProfileMismatch {
        lane_count: u32,
        active_pairs: u32,
    },
    MissingLogicalEndpoint,
    UnexpectedEndpoint {
        actual: String,
        expected: String,
    },
    StrandMismatch {
        actual: u16,
        expected: u16,
    },
    MediumMismatch {
        actual: CableMedium,
        expected: CableMedium,
    },
    AmbiguousLogicalEndpoint {
        port: String,
        peer_count: usize,
    },
    Cycle,
    UnboundTermination,
    OrphanCable {
        mate_key: String,
    },
    /// A panel-crossing face connector contradicts the panel's effective
    /// declared connector type for that side.
    PanelCrossProfileMismatch {
        side: String,
        connector_type: String,
        declared: String,
    },
}

impl fmt::Display for PhysicalRouteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DiagnosticConnectionOutOfRange {
                connection_index,
                connection_count,
            } => write!(
                f,
                "diagnostic connection index {connection_index} is outside the bound fabric's {connection_count} authored connections"
            ),
            Self::MissingPanelWiring => f.write_str("panel is missing authoritative wiring metadata"),
            Self::InvalidPanelWiring { detail } => write!(f, "panel wiring is invalid: {detail}"),
            Self::ConnectorIndex { detail } => write!(f, "connector index is invalid: {detail}"),
            Self::MissingMateKey => {
                f.write_str("connector is missing a non-empty exact mate key")
            }
            Self::InvalidNvlinkRefinement { detail } => {
                write!(f, "NVLink physical refinement is invalid: {detail}")
            }
            Self::InvalidAuthoredCableMembership { detail } => write!(f, "authored cable membership is invalid: {detail}"),
            Self::InvalidMaterializedCableEvidence { detail } => {
                write!(f, "materialized cable evidence is invalid: {detail}")
            }
            Self::InvalidCableLength { detail } => {
                write!(f, "physical cable length is invalid: {detail}")
            }
            Self::MissingSourceConnector { port } => {
                write!(f, "source port '{port}' has no exact physical connector")
            }
            Self::MissingIndexedConnector => f.write_str("connector is absent from the exact connector index"),
            Self::MissingMateCable => {
                f.write_str("connector has no exact two-ended mate cable; no complete physical route exists")
            }
            Self::MissingMatePeer { peer_connector_id } => write!(
                f,
                "mate connector '{peer_connector_id}' is absent from the exact connector index"
            ),
            Self::MissingCableMedium => f.write_str(
                "mated cable connector is missing its exact medium; route traversal does not infer one",
            ),
            Self::MissingPanel => f.write_str("typed panel connector refers to an unknown panel"),
            Self::MissingOppositeFace { expected_connector_id } => write!(
                f,
                "authored panel crossing requires missing opposite-face connector '{expected_connector_id}'"
            ),
            Self::InvalidLaneMapping { detail } => {
                write!(f, "panel lane mapping is invalid: {detail}")
            }
            Self::InvalidLaneCount { lane_count } => {
                write!(f, "logical connector lane count {lane_count} is invalid")
            }
            Self::LaneOutOfRange { lane_count } => write!(
                f,
                "logical lane ordinal is outside the connector's {lane_count} lanes"
            ),
            Self::MissingLaneFaceEvidence => f.write_str(
                "lane traversal requires exact transceiver connector_lane_ports evidence",
            ),
            Self::MissingActivePairProfile { connector_type } => write!(
                f,
                "connector type '{connector_type}' has no canonical active-pair profile"
            ),
            Self::LaneProfileMismatch {
                lane_count,
                active_pairs,
            } => write!(
                f,
                "transceiver face declares {lane_count} logical lanes but the canonical connector profile has {active_pairs} active pairs"
            ),
            Self::MissingLogicalEndpoint => {
                f.write_str("bound terminal connector has no exact logical endpoint for this lane")
            }
            Self::UnexpectedEndpoint { actual, expected } => write!(
                f,
                "complete physical route ends at '{actual}', expected '{expected}'"
            ),
            Self::StrandMismatch { actual, expected } => write!(
                f,
                "complete physical route carries {actual} strands, expected {expected}"
            ),
            Self::MediumMismatch { actual, expected } => write!(
                f,
                "complete physical route uses medium {actual:?}, expected {expected:?}"
            ),
            Self::AmbiguousLogicalEndpoint { port, peer_count } => write!(
                f,
                "logical endpoint '{port}' has {peer_count} authored peers"
            ),
            Self::Cycle => f.write_str("physical connector route contains a cycle"),
            Self::UnboundTermination => f.write_str(
                "route terminated at an unbound non-panel connector before reaching a complete physical route",
            ),
            Self::OrphanCable { mate_key } => write!(
                f,
                "physical cable '{mate_key}' is not covered by any complete endpoint route"
            ),
            Self::PanelCrossProfileMismatch {
                side,
                connector_type,
                declared,
            } => write!(
                f,
                "panel {side} face connector type '{connector_type}' contradicts the declared {side} type '{declared}'"
            ),
        }
    }
}

/// Complete structured context for a physical-route validation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalRouteError {
    pub connection: Option<PhysicalConnectionPath>,
    pub connector_id: Option<ConnectorId>,
    pub panel_id: Option<String>,
    pub lane_ordinal: Option<u32>,
    pub reason: PhysicalRouteFailure,
}

impl fmt::Display for PhysicalRouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("physical route validation failed")?;
        if let Some(connection) = &self.connection {
            write!(
                f,
                " for connection '{} -> {}'",
                connection.source_port, connection.target_port
            )?;
        }
        if let Some(connector_id) = &self.connector_id {
            write!(f, " at connector '{connector_id}'")?;
        }
        if let Some(lane_ordinal) = self.lane_ordinal {
            write!(f, " lane {lane_ordinal}")?;
        }
        if let Some(panel_id) = &self.panel_id {
            write!(f, " on panel '{panel_id}'")?;
        }
        write!(f, ": {}", self.reason)
    }
}

impl std::error::Error for PhysicalRouteError {}

/// Borrowed logical connection context for route failures (RT-ARCH-079).
///
/// Successful traversal never owns the endpoint strings; they become a
/// [`PhysicalConnectionPath`] only when a failure is reported.
#[derive(Debug, Clone, Copy)]
struct RouteContext<'a> {
    source_port: &'a str,
    target_port: &'a str,
}

impl RouteContext<'_> {
    fn to_path(self) -> PhysicalConnectionPath {
        PhysicalConnectionPath {
            source_port: self.source_port.to_string(),
            target_port: self.target_port.to_string(),
        }
    }
}

fn route_error(
    connection: Option<&RouteContext<'_>>,
    connector_id: Option<&ConnectorId>,
    panel_id: Option<&str>,
    lane_ordinal: Option<u32>,
    reason: PhysicalRouteFailure,
) -> PhysicalRouteError {
    PhysicalRouteError {
        connection: connection.map(|context| context.to_path()),
        connector_id: connector_id.cloned(),
        panel_id: panel_id.map(str::to_string),
        lane_ordinal,
        reason,
    }
}

/// Diagnose panel metadata and physical coverage using connector profiles
/// compiled into the current process.
///
/// The marker-bearing result is suitable for rendering, not checked proof.
pub fn diagnose_physical_routes(
    fabric: Arc<FabricDef>,
) -> Result<DiagnosticConnectorIndex, PhysicalRouteError> {
    let index = validate_physical_routes(&fabric)?;
    Ok(DiagnosticConnectorIndex::from_current_process_defaults(
        fabric, index,
    ))
}

/// Diagnose source-backed routes and persist their exact materialized cable
/// membership before binding the immutable fabric to the returned index.
///
/// This remains a current-process diagnostic interpretation, not checked
/// connector-profile evidence. The combined entry point prevents callers from
/// retaining an index across the permitted `segment_cable_ids` mutation.
pub fn diagnose_physical_routes_with_materialized_segments(
    mut fabric: FabricDef,
    materialized: &MaterializedView,
) -> anyhow::Result<DiagnosticConnectorIndex> {
    let mate_to_materialized_id = exact_materialized_cable_ids_by_mate_key(materialized)?;
    let index = validate_physical_routes(&fabric)?;
    let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)?;

    // Keep only the segment IDs for the route currently being assigned.
    // A Vec<Option<Vec<_>>> indexed by every logical connection costs hundreds
    // of MiB at 2 GW scale before retaining a single cable identity.
    // RT-ARCH-105: an assembly leg's single shared segment identity is the
    // assembly id, already proven by `validate_physical_routes`; keep it.
    let assembly_ids: HashSet<String> = fabric
        .cable_assemblies
        .iter()
        .map(|assembly| assembly.id.clone())
        .collect();
    // RT-ARCH-105 schema 2 multi-segment legs, already proven above.
    let hops = if fabric.cable_assemblies.is_empty() {
        BTreeMap::new()
    } else {
        fabric_model::cable_assembly::assembly_hops(
            &fabric,
            &fabric
                .checked_connector_catalog()
                .map_err(anyhow::Error::msg)?,
        )
        .map_err(anyhow::Error::msg)?
    };
    let authored_ids: HashMap<String, String> = fabric
        .connectors
        .iter()
        .filter_map(|c| Some((c.mate_key.clone()?, c.authored_cable_id.clone()?)))
        .collect();
    let authored_id_refs: HashMap<&str, &str> = authored_ids
        .iter()
        .map(|(key, id)| (key.as_str(), id.as_str()))
        .collect();
    let nvlink_ports: HashSet<String> = fabric
        .nvlink_port_paths()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for connection_index in 0..fabric.connections.len() {
        let connection = &fabric.connections[connection_index];
        if nvlink_ports.contains(connection.src_path.as_str())
            && nvlink_ports.contains(connection.dst_path.as_str())
        {
            continue;
        }
        if let [segment] = fabric.connections[connection_index]
            .segment_cable_ids
            .as_slice()
        {
            if assembly_ids.contains(segment) {
                continue;
            }
        }
        let segment_ids = {
            let connection = &fabric.connections[connection_index];
            let hop = hops.get(&connection_index);
            let route = match hop {
                Some(hops) => {
                    let mut scratch = RouteScratch::default();
                    let ends = trace_assembly_hop_remainder(
                        &fabric,
                        &index,
                        &panels,
                        &mut scratch,
                        connection,
                        hops,
                        &authored_id_refs,
                    )?;
                    TracedRoute::new(&fabric, ends, &scratch.steps).to_owned_route()
                }
                None => trace_physical_route_for_connection_indexed(
                    &fabric, &index, &panels, connection,
                )?,
            };
            let mut seen = HashSet::new();
            let mut segment_ids = Vec::new();
            for segment in &route.segments {
                let PhysicalRouteSegment::Cable { mate_key, .. } = segment else {
                    continue;
                };
                let cable_id = mate_to_materialized_id
                    .get(mate_key.as_str())
                    .copied()
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "physical route mate key '{}' has no exact materialized cable identity",
                            mate_key
                        )
                    })?;
                anyhow::ensure!(
                    seen.insert(cable_id),
                    "connection {} repeats exact physical cable segment '{}'",
                    connection.canonical_cable_identity(),
                    cable_id
                );
                segment_ids.push(cable_id.to_string());
            }
            anyhow::ensure!(
                !segment_ids.is_empty(),
                "connection {} has no exact physical cable segments",
                connection.canonical_cable_identity()
            );
            // The assembly keeps its own identity at its first/last position.
            if let Some([hop]) = hop.map(Vec::as_slice) {
                let at = if hop.segment_index == 0 {
                    0
                } else {
                    segment_ids.len()
                };
                segment_ids.insert(at, hop.assembly.clone());
            }
            segment_ids
        };
        fabric.connections[connection_index].segment_cable_ids = segment_ids;
    }

    let fabric = Arc::new(fabric);
    Ok(DiagnosticConnectorIndex::from_current_process_defaults(
        fabric, index,
    ))
}

/// Bind a source fabric, the materialized physical-rendering fields checked
/// against it, and the diagnostic connector index into one immutable context.
///
/// This does not check or commit to unrelated materialized facility, policy,
/// BOM, or presentation sections.
pub fn diagnose_source_rendering_context(
    fabric: FabricDef,
    materialized: Arc<MaterializedView>,
    materialize_defaults: MaterializeDefaults,
) -> anyhow::Result<DiagnosticRenderingContext> {
    let connector_index =
        diagnose_physical_routes_with_materialized_segments(fabric, &materialized)?;
    validate_rendering_correspondence(
        &connector_index,
        &materialized,
        true,
        false,
        Some(materialize_defaults),
    )?;
    Ok(DiagnosticRenderingContext::from_corresponding_inputs(
        connector_index,
        materialized,
    ))
}

/// Internal source-local route validation.
///
/// This does not cross a public authority boundary; public callers receive a
/// [`DiagnosticConnectorIndex`] from [`diagnose_physical_routes`] instead.
pub(crate) fn validate_physical_routes(
    fabric: &FabricDef,
) -> Result<ConnectorIndex, PhysicalRouteError> {
    validate_physical_routes_with_summary(fabric).map(|validation| validation.index)
}

/// The connector profiles a fabric's routes resolve through: the built-in catalog extended by
/// the connectors the design authored (RT-ARCH-740).
fn fabric_connector_catalog(
    fabric: &FabricDef,
) -> Result<BTreeMap<String, ConnectorSpec>, PhysicalRouteError> {
    fabric.connector_profiles().map_err(|error| {
        route_error(
            None,
            None,
            None,
            None,
            PhysicalRouteFailure::ConnectorIndex {
                detail: error.to_string(),
            },
        )
    })
}

/// Share successful topology preparation within one immutable native operation.
#[cfg(test)]
pub(crate) fn validate_physical_routes_with_projection(
    context: &fabric_model::nvlink_projection::NvlinkProjectionContext<'_>,
) -> Result<ConnectorIndex, PhysicalRouteError> {
    match validate_physical_routes_with_projection_visiting(context, &mut |_, _, _| {
        Ok::<(), std::convert::Infallible>(())
    }) {
        Ok(index) => Ok(index),
        Err(PhysicalRouteValidationError::Route(error)) => Err(error),
        Err(PhysicalRouteValidationError::Visitor(never)) => match never {},
    }
}

/// Validate each physical route through `context` and show each validated route to
/// `visitor` in the same single traversal (RT-ARCH-817: the optical loss budget reads the steps of
/// the routes the check already walks instead of walking them again).
#[cfg(feature = "verilog")]
pub(crate) fn validate_physical_routes_with_projection_visiting<E>(
    context: &fabric_model::nvlink_projection::NvlinkProjectionContext<'_>,
    visitor: &mut impl FnMut(usize, &ConnectionDef, ValidatedPhysicalRouteView<'_>) -> Result<(), E>,
) -> Result<ConnectorIndex, PhysicalRouteValidationError<E>> {
    let catalog =
        fabric_connector_catalog(context.fabric()).map_err(PhysicalRouteValidationError::Route)?;
    let projection = PhysicalRouteProjection::build_with_catalog(context.fabric(), &catalog)
        .map_err(PhysicalRouteValidationError::Route)?;
    fabric_model::stage_timing::mark("routes_projection_built");
    validate_route_coverage(
        RouteTopology::Shared(context),
        &projection.index,
        &projection.panels,
        &projection.hops,
        NvlinkRouteEvidence::SourceConnections,
        &mut |ordinal, connection, route, _| {
            let _visit = fabric_model::stage_timing::span("routes.visit");
            visitor(ordinal, connection, ValidatedPhysicalRouteView { route })
        },
    )?;
    fabric_model::stage_timing::mark("routes_coverage_validated");
    Ok(projection.index)
}

/// Validate connector-backed physical routes reconstructed from a materialized
/// artifact that intentionally does not persist logical `ConnectionDef` rows.
///
/// Non-NVLink routes are traced from their exact bound connector faces. NVLink
/// routes additionally require one persisted `MvCable` witness per canonical
/// Simplex mate pair. This entry point is deliberately separate from
/// [`validate_physical_routes`]: source-backed validation must continue to
/// require authored/expanded logical NVLink connections.
pub fn diagnose_materialized_physical_routes(
    fabric: Arc<FabricDef>,
    cables: &[MvCable],
) -> Result<DiagnosticConnectorIndex, PhysicalRouteError> {
    let index = validate_materialized_physical_routes(&fabric, cables)?;
    Ok(DiagnosticConnectorIndex::from_current_process_defaults(
        fabric, index,
    ))
}

/// Bind a fabric reconstructed from a materialized artifact to the artifact's
/// connector, route, and detail-rendering fields after narrow correspondence
/// validation.
///
/// This does not check or commit to the complete materialized artifact.
pub fn diagnose_materialized_rendering_context(
    fabric: FabricDef,
    materialized: Arc<MaterializedView>,
) -> anyhow::Result<DiagnosticRenderingContext> {
    let connector_index =
        diagnose_materialized_physical_routes(Arc::new(fabric), &materialized.cables)?;
    validate_rendering_correspondence(&connector_index, &materialized, false, true, None)?;
    Ok(DiagnosticRenderingContext::from_corresponding_inputs(
        connector_index,
        materialized,
    ))
}

fn exact_position(left: Option<PositionDef>, right: Option<PositionDef>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.x.to_bits() == right.x.to_bits()
                && left.y.to_bits() == right.y.to_bits()
                && left.z.to_bits() == right.z.to_bits()
        }
        _ => false,
    }
}

fn exact_part_with_qty(
    left: Option<&PartSpec>,
    right: Option<&PartSpec>,
    expected_qty: Option<u32>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.manufacturer == right.manufacturer
                && left.part_number == right.part_number
                && left.sku == right.sku
                && left.vendor == right.vendor
                && left.model == right.model
                && left.description == right.description
                && left.uom == right.uom
                && left.qty == expected_qty.unwrap_or(right.qty)
                && left.tags == right.tags
                && match (left.unit_price, right.unit_price) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left.to_bits() == right.to_bits(),
                    _ => false,
                }
                && left.currency == right.currency
        }
        _ => false,
    }
}

fn exact_part(left: Option<&PartSpec>, right: Option<&PartSpec>) -> bool {
    exact_part_with_qty(left, right, None)
}

fn authored_position_matches(source: Option<PositionDef>, rendered: Option<PositionDef>) -> bool {
    source.is_none() || exact_position(source, rendered)
}

fn exact_ports(left: &[fabric_model::PortDef], right: &[fabric_model::PortDef]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.index == right.index
                && left.path == right.path
                && left.direction == right.direction
        })
}

fn validate_rendered_switch(
    rendered: &fabric_model::MvDevice,
    source: &SwitchDef,
    hierarchy: &GraphHierarchyIndex<'_>,
    ordinal: usize,
) -> anyhow::Result<()> {
    let node = hierarchy.node(&source.path).map_err(anyhow::Error::msg)?;
    let rack_id = hierarchy
        .ancestor(&source.path, NodeKind::Rack)
        .map_err(anyhow::Error::msg)?
        .map(|rack| rack.path.as_str());
    anyhow::ensure!(
        rendered.path == source.path
            && rendered.name == source.name
            && rendered.device_type == "switch"
            && rendered.node_kind == node.kind
            && rendered.tier.as_deref() == Some(source.tier.as_str())
            && rendered.rack_id.as_deref() == rack_id
            && rendered.num_ports == source.num_ports
            && exact_ports(&rendered.ports, &source.ports)
            && rendered.nvlink_ports.is_empty()
            && authored_position_matches(source.position_3d, rendered.position)
            && rendered.height_u == source.height_u
            && exact_part(rendered.part.as_ref(), source.part.as_ref()),
        "diagnostic rendering device at ordinal {} does not correspond to bound switch '{}' identity, hierarchy, ports, position, height, or part",
        ordinal,
        source.path
    );
    Ok(())
}

fn validate_rendered_compute(
    rendered: &fabric_model::MvDevice,
    source: &ComputeDef,
    hierarchy: &GraphHierarchyIndex<'_>,
    ordinal: usize,
) -> anyhow::Result<()> {
    let node = hierarchy.node(&source.path).map_err(anyhow::Error::msg)?;
    let rack_id = hierarchy
        .ancestor(&source.path, NodeKind::Rack)
        .map_err(anyhow::Error::msg)?
        .map(|rack| rack.path.as_str());
    anyhow::ensure!(
        rendered.path == source.path
            && rendered.name == source.name
            && rendered.device_type == "compute"
            && rendered.node_kind == node.kind
            && rendered.tier.is_none()
            && rendered.rack_id.as_deref() == rack_id
            && rendered.num_ports == source.num_nics
            && exact_ports(&rendered.ports, &source.ports)
            && exact_ports(&rendered.nvlink_ports, &source.nvlink_ports)
            && authored_position_matches(source.position_3d, rendered.position)
            && rendered.height_u == source.height_u
            && exact_part(rendered.part.as_ref(), source.part.as_ref()),
        "diagnostic rendering device at ordinal {} does not correspond to bound compute '{}' identity, hierarchy, ports, position, height, or part",
        ordinal,
        source.path
    );
    Ok(())
}

fn validate_rendering_correspondence(
    connector_index: &DiagnosticConnectorIndex,
    materialized: &MaterializedView,
    validate_cable_bijection: bool,
    materialized_is_source: bool,
    materialize_defaults: Option<MaterializeDefaults>,
) -> anyhow::Result<()> {
    let fabric = connector_index.fabric_for_diagnostic_rendering();
    anyhow::ensure!(
        fabric.binary_cable_position_maps == materialized.binary_cable_position_maps,
        "diagnostic rendering binary position maps disagree with bound source"
    );
    let index = connector_index.index_for_diagnostic_rendering();
    if validate_cable_bijection {
        validate_materialized_cable_bijection(
            fabric,
            index,
            &materialized.cables,
            true,
            materialize_defaults,
        )?;
    }

    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        materialized.racks.len() == fabric.racks.len(),
        "diagnostic rendering inputs disagree on rack count: materialized {}, fabric {}",
        materialized.racks.len(),
        fabric.racks.len()
    );
    for (ordinal, (rendered, source)) in materialized.racks.iter().zip(&fabric.racks).enumerate() {
        let hall_id = hierarchy
            .ancestor(&source.id, NodeKind::Hall)
            .map_err(anyhow::Error::msg)?
            .map(|hall| hall.path.as_str());
        anyhow::ensure!(
            rendered.id == source.id
                && rendered.hall_id.as_deref() == hall_id
                && rendered.row == source.row
                && rendered.position == source.position
                && authored_position_matches(source.position_3d, rendered.position_3d)
                && rendered.rack_type == source.rack_type
                && rendered.template == source.template,
            "diagnostic rendering rack at ordinal {} does not correspond to bound rack '{}'",
            ordinal,
            source.id
        );
    }

    anyhow::ensure!(
        materialized.connectors.len() == fabric.connectors.len(),
        "diagnostic rendering inputs disagree on connector count: materialized {}, fabric {}",
        materialized.connectors.len(),
        fabric.connectors.len()
    );
    let catalog = fabric.connector_profiles()?;
    for (ordinal, (rendered, source)) in materialized
        .connectors
        .iter()
        .zip(&fabric.connectors)
        .enumerate()
    {
        let profile = index
            .connector_profile(&source.connector_type)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "fabric connector '{}' has no captured diagnostic profile",
                    source.id
                )
            })?;
        anyhow::ensure!(
            rendered.id == source.id
                && rendered.connector_type == source.connector_type
                && rendered.capacity == profile.position_count
                && rendered.bind_port == source.bind_port
                && rendered.parent == source.parent
                && rendered.parent_index == source.parent_index
                && exact_position(rendered.position, source.position)
                && rendered.mate_key == source.mate_key
                && rendered.bundle == source.bundle_name
                && rendered.label == source.label
                && if materialized_is_source && source.label_positions.is_none() {
                    rendered
                        .position_labels
                        .as_ref()
                        .map_or(true, |labels| {
                            labels.len() == usize::from(rendered.capacity)
                        })
                } else {
                    fabric_model::validate_materialized_connector_position_labels(
                        source, rendered, &catalog,
                    )
                    .is_ok()
                }
                && rendered.medium == source.medium
                && exact_part(rendered.part.as_ref(), source.part.as_ref()),
            "diagnostic rendering connector at ordinal {} does not correspond to bound fabric connector '{}'",
            ordinal,
            source.id
        );
    }

    anyhow::ensure!(
        materialized.transceivers.len() == fabric.transceivers.len(),
        "diagnostic rendering inputs disagree on transceiver count: materialized {}, fabric {}",
        materialized.transceivers.len(),
        fabric.transceivers.len()
    );
    for (ordinal, (rendered, source)) in materialized
        .transceivers
        .iter()
        .zip(&fabric.transceivers)
        .enumerate()
    {
        anyhow::ensure!(
            rendered.id == source.id
                && rendered.catalog_ref == source.catalog_ref
                && rendered.form_factor == source.form_factor
                && rendered.capacity_bps == source.capacity_bps
                && rendered.bind_port == source.bind_port
                && rendered.connectors == source.connector_ids
                && rendered.connector_types == source.connector_types
                && rendered.connector_lane_ports == source.connector_lane_ports
                && rendered.device_path == source.device_path
                && rendered.port_index == source.port_index
                && rendered.port_label == source.port_label
                && exact_part(rendered.part.as_ref(), source.part.as_ref()),
            "diagnostic rendering transceiver at ordinal {} does not correspond to bound fabric transceiver '{}'",
            ordinal,
            source.id
        );
    }

    let expected_device_count = fabric
        .switches
        .len()
        .checked_add(fabric.computes.len())
        .and_then(|count| {
            fabric.groups.iter().try_fold(count, |count, group| {
                count
                    .checked_add(group.switches.len())
                    .and_then(|count| count.checked_add(group.computes.len()))
            })
        })
        .ok_or_else(|| anyhow::anyhow!("bound fabric device count overflows usize"))?;
    anyhow::ensure!(
        materialized.devices.len() == expected_device_count,
        "diagnostic rendering inputs disagree on device count: materialized {}, fabric {}",
        materialized.devices.len(),
        expected_device_count
    );
    if materialized_is_source {
        anyhow::ensure!(
            fabric.groups.is_empty(),
            "materialized reconstruction must not invent source grouping"
        );
        let mut switches = fabric.switches.iter();
        let mut computes = fabric.computes.iter();
        for (ordinal, rendered) in materialized.devices.iter().enumerate() {
            // Role dispatch uses the exact typed node kind (RT-ARCH-059);
            // `device_type` is display metadata checked only for correspondence.
            match &rendered.node_kind {
                NodeKind::Switch | NodeKind::Gpu | NodeKind::NvSwitch => validate_rendered_switch(
                    rendered,
                    switches.next().ok_or_else(|| {
                        anyhow::anyhow!(
                            "materialized device ordinal {} has no reconstructed switch",
                            ordinal
                        )
                    })?,
                    &hierarchy,
                    ordinal,
                )?,
                NodeKind::Compute => validate_rendered_compute(
                    rendered,
                    computes.next().ok_or_else(|| {
                        anyhow::anyhow!(
                            "materialized device ordinal {} has no reconstructed compute",
                            ordinal
                        )
                    })?,
                    &hierarchy,
                    ordinal,
                )?,
                other => anyhow::bail!(
                    "materialized device ordinal {} has impossible device node_kind {:?}",
                    ordinal,
                    other
                ),
            }
        }
        anyhow::ensure!(
            switches.next().is_none() && computes.next().is_none(),
            "materialized reconstruction retains devices absent from its bound view"
        );
    } else {
        let mut device_ordinal = 0usize;
        for source in &fabric.switches {
            validate_rendered_switch(
                &materialized.devices[device_ordinal],
                source,
                &hierarchy,
                device_ordinal,
            )?;
            device_ordinal += 1;
        }
        for source in &fabric.computes {
            validate_rendered_compute(
                &materialized.devices[device_ordinal],
                source,
                &hierarchy,
                device_ordinal,
            )?;
            device_ordinal += 1;
        }
        for group in &fabric.groups {
            for source in &group.switches {
                validate_rendered_switch(
                    &materialized.devices[device_ordinal],
                    source,
                    &hierarchy,
                    device_ordinal,
                )?;
                device_ordinal += 1;
            }
            for source in &group.computes {
                validate_rendered_compute(
                    &materialized.devices[device_ordinal],
                    source,
                    &hierarchy,
                    device_ordinal,
                )?;
                device_ordinal += 1;
            }
        }
    }

    anyhow::ensure!(
        materialized.panels.len() == fabric.panels.len(),
        "diagnostic rendering inputs disagree on panel count: materialized {}, fabric {}",
        materialized.panels.len(),
        fabric.panels.len()
    );
    for (ordinal, (rendered, source)) in materialized.panels.iter().zip(&fabric.panels).enumerate()
    {
        let expected_front: Vec<String> = source.front_ports.clone().unwrap_or_else(|| {
            (0..source.positions)
                .map(|position| {
                    panel_connector_id(&source.id, position, PanelSide::Front).to_string()
                })
                .filter(|connector_id| index.by_id.contains_key(connector_id))
                .collect()
        });
        let expected_back: Vec<String> = source.back_ports.clone().unwrap_or_else(|| {
            (0..source.back_positions.unwrap_or(source.positions))
                .map(|position| {
                    panel_connector_id(&source.id, position, PanelSide::Back).to_string()
                })
                .filter(|connector_id| index.by_id.contains_key(connector_id))
                .collect()
        });
        anyhow::ensure!(
            rendered.id == source.id
                && rendered.rack_id == source.rack_id
                && rendered.positions == source.positions
                && rendered.connector_type == source.connector_type
                && rendered.front_connector == source.front_connector
                && rendered.back_connector == source.back_connector
                && rendered.panel_type == source.panel_type
                && rendered.label == source.label
                && rendered.back_positions == source.back_positions
                && rendered.wiring == source.wiring
                && authored_position_matches(source.position_3d, rendered.position_3d)
                && rendered.height_u == source.height_u
                && rendered
                    .tray
                    .as_ref()
                    .map(|at| (at.tray_id.as_str(), at.position))
                    == source
                        .tray
                        .as_ref()
                        .map(|at| (at.tray.as_str(), at.position))
                && rendered.port_indexing
                    == if source.front_ports.is_some() {
                        fabric_model::materialized::PanelPortIndexing::Ordered
                    } else {
                        fabric_model::materialized::PanelPortIndexing::PanelFaceIds
                    }
                && rendered.ports_front == expected_front
                && rendered.ports_back == expected_back,
            "diagnostic rendering panel at ordinal {} does not correspond to bound panel '{}'",
            ordinal,
            source.id
        );
    }
    Ok(())
}

pub(crate) fn validate_materialized_physical_routes(
    fabric: &FabricDef,
    cables: &[MvCable],
) -> Result<ConnectorIndex, PhysicalRouteError> {
    let connector_catalog = fabric_connector_catalog(fabric)?;
    match validate_physical_routes_with_summary_and_evidence(
        fabric,
        &connector_catalog,
        NvlinkRouteEvidence::MaterializedCables(cables),
        |_, _, _, _| Ok::<(), std::convert::Infallible>(()),
    ) {
        Ok(validation) => Ok(validation.index),
        Err(PhysicalRouteValidationError::Route(error)) => Err(error),
        Err(PhysicalRouteValidationError::Visitor(never)) => match never {},
    }
}

/// Compact route-shape counts produced by the same traversal that proves
/// physical coverage. Counts are per logical connection, so lane-mode routes
/// that share one physical connector cable remain distinct here.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct PhysicalRouteValidation {
    pub index: ConnectorIndex,
    pub non_nvlink_connections: usize,
    pub direct_connections: usize,
    pub through_panel_connections: usize,
    pub nvlink_connections: usize,
    #[cfg(test)]
    pub panel_lookup_count: usize,
}

/// Failure from the shared route proof or from a caller's source contract.
///
/// The visitor runs inside the same traversal that proves connector coverage,
/// so callers can validate every proven logical route without retaining routes
/// or tracing the physical graph a second time.
#[derive(Debug)]
pub(crate) enum PhysicalRouteValidationError<E> {
    Route(PhysicalRouteError),
    Visitor(E),
}

#[derive(Clone, Copy)]
enum NvlinkRouteEvidence<'a> {
    SourceConnections,
    MaterializedCables(&'a [MvCable]),
}

impl<E: fmt::Display> fmt::Display for PhysicalRouteValidationError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Route(error) => error.fmt(f),
            Self::Visitor(error) => write!(f, "physical route source contract failed: {error}"),
        }
    }
}

impl<E> std::error::Error for PhysicalRouteValidationError<E>
where
    E: std::error::Error + 'static,
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Route(error) => Some(error),
            Self::Visitor(error) => Some(error),
        }
    }
}

/// Validate every route and retain exact logical route-shape cardinalities.
pub(crate) fn validate_physical_routes_with_summary(
    fabric: &FabricDef,
) -> Result<PhysicalRouteValidation, PhysicalRouteError> {
    let connector_catalog = fabric_connector_catalog(fabric)?;
    match validate_physical_routes_with_summary_and_catalog(
        fabric,
        &connector_catalog,
        |_, _, _, _| Ok::<(), std::convert::Infallible>(()),
    ) {
        Ok(validation) => Ok(validation),
        Err(PhysicalRouteValidationError::Route(error)) => Err(error),
        Err(PhysicalRouteValidationError::Visitor(never)) => match never {},
    }
}

/// Validate every route and visit each proven logical route once.
///
/// The visitor cannot suppress route coverage: it receives only a route that
/// has already been traced and marked in the exact connector inventory. An
/// error from either proof fails the complete validation.
pub(crate) fn validate_physical_routes_with_summary_and_catalog<E, F>(
    fabric: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    visitor: F,
) -> Result<PhysicalRouteValidation, PhysicalRouteValidationError<E>>
where
    F: FnMut(usize, &ConnectionDef, &TracedRoute<'_, '_>, &ConnectorIndex) -> Result<(), E>,
{
    validate_physical_routes_with_summary_and_evidence(
        fabric,
        connector_catalog,
        NvlinkRouteEvidence::SourceConnections,
        visitor,
    )
}

/// Visit fully validated cable segments using one explicit connector catalog.
///
/// Checked callers must pass the exact catalog whose digest is bound by their
/// resolved-expansion authority. Diagnostic callers must likewise make their
/// use of current-process defaults explicit at their composition boundary.
pub fn visit_validated_physical_cable_segments_with_catalog(
    fabric: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    mut visitor: impl FnMut(
        usize,
        &ConnectionDef,
        ValidatedPhysicalCableSegment<'_>,
    ) -> anyhow::Result<()>,
) -> anyhow::Result<usize> {
    visit_validated_physical_routes_with_catalog(
        fabric,
        connector_catalog,
        |connection_ordinal, connection, route| {
            for segment in route.cable_segments() {
                visitor(connection_ordinal, connection, segment)?;
            }
            Ok(())
        },
    )
}

/// Context prefix rendered for a typed route rejection at an `anyhow` boundary.
pub const PHYSICAL_ROUTE_VALIDATION_CONTEXT: &str =
    "failed to validate exact physical cable routes";

/// Typed failure of [`try_visit_validated_physical_routes_with_catalog`].
///
/// Route rejections keep the engine's structured [`PhysicalRouteError`], with
/// its connection, connector, panel and lane location, so composition layers
/// can carry the cause unchanged and render it only at a reporting boundary.
#[derive(Debug)]
pub enum ValidatedPhysicalRouteVisitError<E> {
    /// The exact physical-route proof rejected the fabric.
    Route(PhysicalRouteError),
    /// The caller's visitor rejected one fully validated route.
    Visitor(E),
    /// Route validation completed over an inventory that is not two-ended.
    OddConnectorInventory { connector_count: usize },
}

impl<E: fmt::Display> fmt::Display for ValidatedPhysicalRouteVisitError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Route(error) => write!(f, "{PHYSICAL_ROUTE_VALIDATION_CONTEXT}: {error}"),
            Self::Visitor(error) => error.fmt(f),
            Self::OddConnectorInventory { .. } => {
                f.write_str("validated physical connector inventory does not form two-ended cables")
            }
        }
    }
}

/// Visit each fully validated logical route once and keep failures typed.
///
/// This is the typed form of [`visit_validated_physical_routes_with_catalog`]:
/// the same single traversal, the same visitor contract, and a typed error.
pub fn try_visit_validated_physical_routes_with_catalog<E>(
    fabric: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    visitor: impl FnMut(usize, &ConnectionDef, ValidatedPhysicalRouteView<'_>) -> Result<(), E>,
) -> Result<usize, ValidatedPhysicalRouteVisitError<E>> {
    PhysicalRouteProjection::build_with_catalog(fabric, connector_catalog)
        .map_err(ValidatedPhysicalRouteVisitError::Route)?
        .try_visit_validated_routes(visitor)
}

thread_local! {
    static PROJECTION_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many physical-route projections the calling thread has built. A run of the route
/// invariants builds one for R1 and R2 together (RT-ARCH-760); a guard reads this before and
/// after.
pub fn projection_builds() -> usize {
    PROJECTION_BUILDS.with(|count| count.get())
}

/// One exact physical-route projection of a fabric (RT-ARCH-079).
///
/// It holds the connector ordinals, mate peers, panel faces and assembly hops
/// that route validation reads. Build it once per fabric and catalog; every
/// route visit over it reuses the same index and traversal scratch instead of
/// rebuilding connector maps.
pub struct PhysicalRouteProjection<'fabric> {
    fabric: &'fabric FabricDef,
    panels: PanelLookupIndex<'fabric>,
    index: ConnectorIndex,
    hops: BTreeMap<usize, Vec<AssemblyHop>>,
}

impl<'fabric> PhysicalRouteProjection<'fabric> {
    /// Build the projection using one explicit connector catalog.
    ///
    /// Checked callers must pass the exact catalog bound by their
    /// resolved-expansion authority, as for
    /// [`try_visit_validated_physical_routes_with_catalog`].
    pub fn build_with_catalog(
        fabric: &'fabric FabricDef,
        connector_catalog: &BTreeMap<String, ConnectorSpec>,
    ) -> Result<Self, PhysicalRouteError> {
        Self::build_with_evidence(
            fabric,
            connector_catalog,
            NvlinkRouteEvidence::SourceConnections,
        )
    }

    fn build_with_evidence(
        fabric: &'fabric FabricDef,
        connector_catalog: &BTreeMap<String, ConnectorSpec>,
        evidence: NvlinkRouteEvidence<'_>,
    ) -> Result<Self, PhysicalRouteError> {
        PROJECTION_BUILDS.with(|count| count.set(count.get() + 1));
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)?;
        validate_all_connectors_keyed(fabric)?;
        let index = ConnectorIndex::build_for_fabric_with_catalog(fabric, connector_catalog)
            .map_err(|error| {
                route_error(
                    None,
                    None,
                    None,
                    None,
                    PhysicalRouteFailure::ConnectorIndex {
                        detail: error.to_string(),
                    },
                )
            })?;
        if let NvlinkRouteEvidence::MaterializedCables(cables) = evidence {
            validate_materialized_cable_bijection(fabric, &index, cables, false, None)?;
        }
        let hops = if fabric.cable_assemblies.is_empty() {
            BTreeMap::new()
        } else {
            // The design's own checked catalog (its authored entries say which connectors are
            // electrical); built once per projection, and only for a design with assemblies.
            let checked = fabric
                .checked_connector_catalog()
                .map_err(|detail| authored_membership_error(None, detail))?;
            fabric_model::cable_assembly::assembly_hops(fabric, &checked)
                .map_err(|detail| authored_membership_error(None, detail))?
        };
        Ok(Self {
            fabric,
            panels,
            index,
            hops,
        })
    }

    /// The exact connector projection shared by every route consumer.
    pub fn connector_index(&self) -> &ConnectorIndex {
        &self.index
    }

    /// Visit each fully validated logical route once over this projection.
    ///
    /// Same contract as [`try_visit_validated_physical_routes_with_catalog`],
    /// without rebuilding the projection.
    pub fn try_visit_validated_routes<E>(
        &self,
        mut visitor: impl FnMut(usize, &ConnectionDef, ValidatedPhysicalRouteView<'_>) -> Result<(), E>,
    ) -> Result<usize, ValidatedPhysicalRouteVisitError<E>> {
        let validation = self.validate_routes(
            NvlinkRouteEvidence::SourceConnections,
            &mut |connection_ordinal, connection, route, _| {
                visitor(
                    connection_ordinal,
                    connection,
                    ValidatedPhysicalRouteView { route },
                )
            },
        );
        match validation {
            Ok(_) => {}
            Err(PhysicalRouteValidationError::Route(error)) => {
                return Err(ValidatedPhysicalRouteVisitError::Route(error))
            }
            Err(PhysicalRouteValidationError::Visitor(error)) => {
                return Err(ValidatedPhysicalRouteVisitError::Visitor(error))
            }
        }
        let connector_count = self.fabric.connectors.len();
        if connector_count % 2 != 0 {
            return Err(ValidatedPhysicalRouteVisitError::OddConnectorInventory {
                connector_count,
            });
        }
        Ok(connector_count / 2)
    }

    fn validate_routes<E, F>(
        &self,
        evidence: NvlinkRouteEvidence<'_>,
        visitor: &mut F,
    ) -> Result<PhysicalRouteCounts, PhysicalRouteValidationError<E>>
    where
        F: FnMut(usize, &ConnectionDef, &TracedRoute<'_, '_>, &ConnectorIndex) -> Result<(), E>,
    {
        validate_route_coverage(
            RouteTopology::Fresh(self.fabric),
            &self.index,
            &self.panels,
            &self.hops,
            evidence,
            visitor,
        )
    }
}

/// Visit each fully validated logical route once using an explicit catalog.
///
/// The callback receives a borrowed cable-only route view. It cannot retain
/// engine route storage or inspect internal panel-crossing diagnostics, but it
/// can derive route-level invariants without reconstructing connector IDs.
pub fn visit_validated_physical_routes_with_catalog(
    fabric: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    visitor: impl FnMut(usize, &ConnectionDef, ValidatedPhysicalRouteView<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<usize> {
    match try_visit_validated_physical_routes_with_catalog(fabric, connector_catalog, visitor) {
        Ok(cables) => Ok(cables),
        Err(ValidatedPhysicalRouteVisitError::Route(error)) => {
            Err(anyhow::Error::new(error)).context(PHYSICAL_ROUTE_VALIDATION_CONTEXT)
        }
        Err(ValidatedPhysicalRouteVisitError::Visitor(error)) => Err(error),
        Err(error @ ValidatedPhysicalRouteVisitError::OddConnectorInventory { .. }) => {
            Err(anyhow::anyhow!("{error}"))
        }
    }
}

fn validate_physical_routes_with_summary_and_evidence<E, F>(
    fabric: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    evidence: NvlinkRouteEvidence<'_>,
    mut visitor: F,
) -> Result<PhysicalRouteValidation, PhysicalRouteValidationError<E>>
where
    F: FnMut(usize, &ConnectionDef, &TracedRoute<'_, '_>, &ConnectorIndex) -> Result<(), E>,
{
    let projection =
        PhysicalRouteProjection::build_with_evidence(fabric, connector_catalog, evidence)
            .map_err(PhysicalRouteValidationError::Route)?;
    let route_counts = projection.validate_routes(evidence, &mut visitor)?;
    #[cfg(test)]
    let panel_lookup_count = projection.panels.lookup_count();
    Ok(PhysicalRouteValidation {
        index: projection.index,
        non_nvlink_connections: route_counts.non_nvlink_connections,
        direct_connections: route_counts.direct_connections,
        through_panel_connections: route_counts.through_panel_connections,
        nvlink_connections: route_counts.nvlink_connections,
        #[cfg(test)]
        panel_lookup_count,
    })
}

fn validate_all_connectors_keyed(fabric: &FabricDef) -> Result<(), PhysicalRouteError> {
    for connector in &fabric.connectors {
        if connector
            .mate_key
            .as_deref()
            .is_some_and(|mate_key| !mate_key.is_empty())
        {
            continue;
        }
        return Err(route_error(
            None,
            Some(&connector.id),
            panel_id(&connector.id),
            None,
            PhysicalRouteFailure::MissingMateKey,
        ));
    }
    fabric_model::cable_naming::validate_authored_cable_ids(&fabric.connectors)
        .map_err(|detail| authored_membership_error(None, detail))?;
    Ok(())
}

fn authored_membership_error(
    connection: Option<&ConnectionDef>,
    detail: String,
) -> PhysicalRouteError {
    let context = connection.map(|c| RouteContext {
        source_port: &c.src_path,
        target_port: &c.dst_path,
    });
    route_error(
        context.as_ref(),
        None,
        None,
        None,
        PhysicalRouteFailure::InvalidAuthoredCableMembership { detail },
    )
}

/// The declared segment IDs must be exactly the unordered authored identities
/// of the traced cables, without duplicates. `skip` excludes one declared
/// segment (an RT-ARCH-105 assembly hop proven separately). Allocation-free:
/// equal duplicate-free sets have equal size, so the quadratic comparison is
/// bounded by the route's cable count.
fn validate_authored_route_membership(
    connection: &ConnectionDef,
    skip: Option<usize>,
    route: &TracedRoute<'_, '_>,
    ids: &HashMap<&str, &str>,
) -> Result<(), PhysicalRouteError> {
    let declared = || {
        connection
            .segment_cable_ids
            .iter()
            .enumerate()
            .filter(move |(position, _)| Some(*position) != skip)
            .map(|(_, id)| id.as_str())
    };
    // Pre-cutover source producers carry neither explicit connector identities
    // nor connection membership. Do not manufacture their identity from names.
    if declared().next().is_none() && route.cable_mate_keys().all(|key| !ids.contains_key(key)) {
        return Ok(());
    }
    for key in route.cable_mate_keys() {
        if !ids.contains_key(key) {
            return Err(authored_membership_error(
                Some(connection),
                format!("traced segment {key} lacks explicit authored identity"),
            ));
        }
    }
    let actual = || route.cable_mate_keys().map(|key| ids[key]);
    let declared_count = declared().count();
    let exact = declared_count <= route.steps.len()
        && declared()
            .enumerate()
            .all(|(position, id)| declared().skip(position + 1).all(|other| other != id))
        && actual().all(|id| declared().any(|other| other == id))
        && declared().all(|id| actual().any(|other| other == id));
    if !exact {
        return Err(authored_membership_error(Some(connection),"declared segment IDs must be the exact unordered physical route membership without duplicates".into()));
    }
    Ok(())
}

fn materialized_cable_error(
    connector_id: Option<&ConnectorId>,
    detail: String,
) -> PhysicalRouteError {
    route_error(
        None,
        connector_id,
        connector_id.and_then(panel_id),
        None,
        PhysicalRouteFailure::InvalidMaterializedCableEvidence { detail },
    )
}

fn validate_materialized_length(cable: &MvCable) -> Result<(), PhysicalRouteError> {
    // An unknown length (RT-ARCH-794) is checked against its source by the
    // projection validator; a known one must be exact.
    if let Some(length_m) = cable.length_m {
        if fabric_model::numeric::positive_exact_length(length_m).is_none() {
            return Err(materialized_cable_error(
                None,
                format!(
                    "cable '{}' length must be finite and positive and exactly represent whole \
                     nanometers, got {length_m}m",
                    cable.id
                ),
            ));
        }
    }
    Ok(())
}

fn validate_materialized_cable_bijection(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    cables: &[MvCable],
    public_ids_already_checked: bool,
    materialize_defaults: Option<MaterializeDefaults>,
) -> Result<(), PhysicalRouteError> {
    if !public_ids_already_checked {
        validate_unique_materialized_public_ids(cables)
            .map_err(|error| materialized_cable_error(None, error.to_string()))?;
    }
    let mut witnessed_connectors = vec![false; fabric.connectors.len()];
    let unknown_length_cables = fabric_model::unknown_length_cable_ids(fabric);
    for cable in cables {
        if cable.id.is_empty() {
            return Err(materialized_cable_error(
                None,
                "materialized cable row has an empty public cable identity".to_string(),
            ));
        }
        validate_materialized_length(cable)?;
        let connector_a_id = cable.connector_a.to_string();
        let connector_b_id = cable.connector_b.to_string();
        let connector_a_index = index
            .by_id
            .get(connector_a_id.as_str())
            .copied()
            .ok_or_else(|| {
                materialized_cable_error(
                    Some(&cable.connector_a),
                    format!(
                        "cable '{}' references missing connector '{}'",
                        cable.id, cable.connector_a
                    ),
                )
            })?;
        let connector_b_index = index
            .by_id
            .get(connector_b_id.as_str())
            .copied()
            .ok_or_else(|| {
                materialized_cable_error(
                    Some(&cable.connector_b),
                    format!(
                        "cable '{}' references missing connector '{}'",
                        cable.id, cable.connector_b
                    ),
                )
            })?;
        if connector_a_index == connector_b_index {
            return Err(materialized_cable_error(
                Some(&cable.connector_a),
                format!(
                    "cable '{}' terminates twice on connector '{}'",
                    cable.id, cable.connector_a
                ),
            ));
        }
        if witnessed_connectors[connector_a_index] || witnessed_connectors[connector_b_index] {
            return Err(materialized_cable_error(
                Some(&cable.connector_a),
                format!(
                    "cable '{}' reuses an endpoint already witnessed by another materialized cable row",
                    cable.id
                ),
            ));
        }

        let connector_a = &fabric.connectors[connector_a_index];
        let connector_b = &fabric.connectors[connector_b_index];
        let expected_bundle = match (&connector_a.bundle_name, &connector_b.bundle_name) {
            (Some(left), Some(right)) if left == right => Some(left.as_str()),
            _ => None,
        };
        let expected_part = match (&connector_a.part, &connector_b.part) {
            (Some(left), Some(right)) if left.part_number == right.part_number => Some(left),
            _ => None,
        };
        if cable.bundle.as_deref() != expected_bundle
            || !exact_part_with_qty(cable.part.as_ref(), expected_part, Some(1))
        {
            return Err(materialized_cable_error(
                Some(&cable.connector_a),
                format!(
                    "cable '{}' does not match its source connector bundle and part projection",
                    cable.id
                ),
            ));
        }
        let expected_length =
            exact_authored_pair_length(connector_a, connector_b).map_err(|error| {
                materialized_cable_error(
                    Some(&cable.connector_a),
                    format!(
                        "cable '{}' has invalid exact source connector lengths: {error}",
                        cable.id
                    ),
                )
            })?;
        if let Some(expected_length) = expected_length {
            let expected_length_m = expected_length.meters();
            if cable.length_m.map(f64::to_bits) != Some(expected_length_m.to_bits()) {
                return Err(materialized_cable_error(
                    Some(&cable.connector_a),
                    format!(
                        "cable '{}' length does not match its exact source connector length",
                        cable.id
                    ),
                ));
            }
        }
        if let Some(defaults) = materialize_defaults {
            fabric_model::validate_materialized_cable_length_projection(
                cable,
                connector_a,
                connector_b,
                defaults,
                unknown_length_cables.contains(cable.mate_key.as_str()),
            )
            .map_err(|error| {
                materialized_cable_error(
                    Some(&cable.connector_a),
                    format!(
                        "cable '{}' length projection is invalid: {}",
                        cable.id, error
                    ),
                )
            })?;
        }
        fabric_model::validate_materialized_cable_class_weight_projection(
            fabric,
            cable,
            connector_a,
            connector_b,
        )
        .map_err(|error| {
            materialized_cable_error(
                Some(&cable.connector_a),
                format!(
                    "cable '{}' class and weight projection is invalid: {}",
                    cable.id, error
                ),
            )
        })?;

        for (connector_id, connector_index, expected_peer) in [
            (&connector_a_id, connector_a_index, &connector_b_id),
            (&connector_b_id, connector_b_index, &connector_a_id),
        ] {
            let connector = &fabric.connectors[connector_index];
            let Some((mate_key, peer_id, strand_count)) =
                mated_end_strings(fabric, index, connector_index)
            else {
                return Err(materialized_cable_error(
                    Some(&connector.id),
                    format!(
                        "cable '{}' connector '{}' has no exact mate pair",
                        cable.id, connector_id
                    ),
                ));
            };
            if mate_key != cable.mate_key
                || &peer_id != expected_peer
                || strand_count != cable.strand_count
                || connector.medium != Some(cable.medium)
            {
                return Err(materialized_cable_error(
                    Some(&connector.id),
                    format!(
                        "cable '{}' does not match connector '{}' exact mate, peer, strand, and medium evidence",
                        cable.id, connector_id
                    ),
                ));
            }
        }
        witnessed_connectors[connector_a_index] = true;
        witnessed_connectors[connector_b_index] = true;
    }

    for (connector_index, connector) in fabric.connectors.iter().enumerate() {
        if !witnessed_connectors[connector_index] {
            return Err(materialized_cable_error(
                Some(&connector.id),
                format!(
                    "connector '{}' has no exact materialized cable row",
                    connector.id
                ),
            ));
        }
    }
    Ok(())
}

/// One exact panel face, borrowed from the fabric (RT-ARCH-079).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FaceKey<'fabric> {
    panel_path: &'fabric str,
    position: u32,
    side: PanelSide,
}

#[cfg(test)]
thread_local! {
    static PANEL_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct PanelLookupIndex<'fabric> {
    by_id: HashMap<&'fabric str, &'fabric PatchPanelDef>,
    /// The connector slice whose ordinals key `faces` and `connectors_by_face`.
    #[cfg(test)]
    connectors: &'fabric [ConnectorDef],
    /// Sparse connector ordinal -> occupied panel face. Lookups borrow no
    /// rendered connector identity.
    faces: HashMap<usize, FaceKey<'fabric>>,
    connectors_by_face: HashMap<FaceKey<'fabric>, usize>,
    /// Authored panel face ports, for RT-ARCH-105 schema 2 assembly hand-overs
    /// that reach a panel face without a binary connector of their own.
    port_faces: HashMap<&'fabric str, FaceKey<'fabric>>,
    #[cfg(test)]
    lookup_count: std::cell::Cell<usize>,
}

impl<'fabric> PanelLookupIndex<'fabric> {
    fn build(
        panels: &'fabric [PatchPanelDef],
        connectors: &'fabric [ConnectorDef],
    ) -> Result<Self, PhysicalRouteError> {
        #[cfg(test)]
        PANEL_INDEX_BUILDS.with(|count| count.set(count.get() + 1));
        let mut by_id = HashMap::with_capacity(panels.len());
        let mut authored_faces = HashMap::new();
        for panel in panels {
            panel.validate_authored_ports().map_err(|error| {
                route_error(
                    None,
                    None,
                    Some(&panel.id),
                    None,
                    PhysicalRouteFailure::InvalidPanelWiring {
                        detail: error.to_string(),
                    },
                )
            })?;
            for (ports, side) in [
                (&panel.front_ports, PanelSide::Front),
                (&panel.back_ports, PanelSide::Back),
            ] {
                for (position, port) in ports.iter().flatten().enumerate() {
                    let face = FaceKey {
                        panel_path: panel.id.as_str(),
                        position: position as u32,
                        side,
                    };
                    if authored_faces.insert(port.as_str(), face).is_some() {
                        return Err(route_error(
                            None,
                            None,
                            Some(&panel.id),
                            None,
                            PhysicalRouteFailure::InvalidPanelWiring {
                                detail: format!("duplicate authored panel terminal '{port}'"),
                            },
                        ));
                    }
                }
            }
            let Some(wiring) = panel.wiring.as_ref() else {
                return Err(route_error(
                    None,
                    None,
                    Some(&panel.id),
                    None,
                    PhysicalRouteFailure::MissingPanelWiring,
                ));
            };
            let back_positions = panel.back_positions.unwrap_or(panel.positions);
            wiring
                .validate(panel.positions, back_positions)
                .map_err(|error| {
                    route_error(
                        None,
                        None,
                        Some(&panel.id),
                        None,
                        PhysicalRouteFailure::InvalidPanelWiring {
                            detail: error.to_string(),
                        },
                    )
                })?;
            if by_id.insert(panel.id.as_str(), panel).is_some() {
                return Err(route_error(
                    None,
                    None,
                    Some(&panel.id),
                    None,
                    PhysicalRouteFailure::InvalidPanelWiring {
                        detail: "duplicate exact panel identity".to_string(),
                    },
                ));
            }
        }
        let mut faces = HashMap::new();
        let mut connectors_by_face = HashMap::new();
        for (connector_index, connector) in connectors.iter().enumerate() {
            let face = connector
                .bind_port
                .as_deref()
                .and_then(|port| authored_faces.get(port))
                .copied()
                .or_else(|| match &connector.id {
                    ConnectorId::PanelFace(face)
                        if by_id
                            .get(face.panel_path.as_str())
                            .is_none_or(|panel| panel.front_ports.is_none()) =>
                    {
                        Some(FaceKey {
                            panel_path: face.panel_path.as_str(),
                            position: face.position,
                            side: face.side,
                        })
                    }
                    _ => None,
                });
            if let Some(face) = face {
                if connectors_by_face.insert(face, connector_index).is_some() {
                    return Err(route_error(
                        None,
                        Some(&connector.id),
                        Some(face.panel_path),
                        None,
                        PhysicalRouteFailure::InvalidPanelWiring {
                            detail: "multiple cable connectors occupy the same panel terminal"
                                .into(),
                        },
                    ));
                }
                faces.insert(connector_index, face);
            }
        }
        let port_faces = authored_faces;
        Ok(Self {
            by_id,
            #[cfg(test)]
            connectors,
            faces,
            connectors_by_face,
            port_faces,
            #[cfg(test)]
            lookup_count: std::cell::Cell::new(0),
        })
    }

    /// Whether the connector at this ordinal occupies a panel face.
    fn is_face(&self, connector_index: usize) -> bool {
        self.faces.contains_key(&connector_index)
    }

    fn get(&self, panel_id: &str) -> Option<&'fabric PatchPanelDef> {
        #[cfg(test)]
        self.lookup_count.set(self.lookup_count.get() + 1);
        self.by_id.get(panel_id).copied()
    }

    #[cfg(test)]
    fn lookup_count(&self) -> usize {
        self.lookup_count.get()
    }
}

#[derive(Debug, Default)]
struct PhysicalRouteCounts {
    non_nvlink_connections: usize,
    direct_connections: usize,
    through_panel_connections: usize,
    nvlink_connections: usize,
}

// Fresh route checks release their preparation as soon as inventory is built.
// Native admission may instead lend its operation-local successful checks.
enum RouteTopology<'context, 'fabric> {
    Fresh(&'fabric FabricDef),
    #[cfg_attr(not(feature = "verilog"), allow(dead_code))]
    Shared(&'context fabric_model::nvlink_projection::NvlinkProjectionContext<'fabric>),
}

impl<'fabric> RouteTopology<'_, 'fabric> {
    fn fabric(&self) -> &'fabric FabricDef {
        match self {
            Self::Fresh(fabric) => fabric,
            Self::Shared(context) => context.fabric(),
        }
    }

    fn inventory(
        &self,
        index: &ConnectorIndex,
    ) -> Result<NvlinkEndpointInventory, PhysicalRouteError> {
        match self {
            Self::Fresh(fabric) => NvlinkEndpointInventory::build(
                &fabric_model::nvlink_projection::NvlinkProjectionContext::new(fabric),
                index,
            ),
            Self::Shared(context) => NvlinkEndpointInventory::build(context, index),
        }
    }
}

fn validate_route_coverage<'fabric, E, F>(
    context: RouteTopology<'_, 'fabric>,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'fabric>,
    hops: &BTreeMap<usize, Vec<AssemblyHop>>,
    evidence: NvlinkRouteEvidence<'_>,
    visitor: &mut F,
) -> Result<PhysicalRouteCounts, PhysicalRouteValidationError<E>>
where
    F: FnMut(usize, &ConnectionDef, &TracedRoute<'_, '_>, &ConnectorIndex) -> Result<(), E>,
{
    let fabric = context.fabric();
    validate_unambiguous_logical_endpoints(fabric, index)
        .map_err(PhysicalRouteValidationError::Route)?;
    // RT-ARCH-079: sized once, so the pass allocates independently of the
    // route count.
    let authored = || {
        fabric
            .connectors
            .iter()
            .filter_map(|c| Some((c.mate_key.as_deref()?, c.authored_cable_id.as_deref()?)))
    };
    let mut authored_ids: HashMap<&str, &str> = HashMap::with_capacity(authored().count());
    authored_ids.extend(authored());
    let nvlink_ports = fabric.nvlink_port_paths();
    let mut nvlink_inventory = context
        .inventory(index)
        .map_err(PhysicalRouteValidationError::Route)?;
    let mut covered_connector_ends = vec![false; fabric.connectors.len()];
    let mut route_counts = PhysicalRouteCounts::default();
    // One traversal scratch reused by every route of this pass.
    let mut scratch = RouteScratch::default();
    // RT-ARCH-105: a leg of a multi-ended cable assembly owns no binary
    // connector pair. Its whole route is proven by the typed assembly check
    // run by the caller (mated terminal faces, carried active pairs,
    // single-leg occupancy), and it never reaches the connector-backed
    // visitor below.
    let assembly_ids: HashSet<&str> = fabric
        .cable_assemblies
        .iter()
        .map(|assembly| assembly.id.as_str())
        .collect();

    if matches!(evidence, NvlinkRouteEvidence::MaterializedCables(_))
        && !fabric.connections.is_empty()
    {
        return Err(PhysicalRouteValidationError::Route(nvlink_inventory_error(
            None,
            "materialized connector-backed validation requires an empty logical connection carrier"
                .to_string(),
        )));
    }

    if fabric.connections.is_empty()
        || matches!(evidence, NvlinkRouteEvidence::MaterializedCables(_))
    {
        let mut ports: Vec<_> = index.by_port.iter().collect();
        ports.sort_by(|(left, _), (right, _)| left.cmp(right));
        let mut traced_faces = HashSet::with_capacity(ports.len());
        for (port, port_ref) in ports {
            if !traced_faces.insert((port_ref.connector_index, port_ref.lane_ordinal)) {
                continue;
            }
            let Some(connector) = fabric.connectors.get(port_ref.connector_index) else {
                continue;
            };
            if panels.is_face(port_ref.connector_index)
                || connector
                    .bind_port
                    .as_deref()
                    .is_some_and(|p| nvlink_ports.contains(p))
                || index
                    .mated_end(port_ref.connector_index)
                    .is_some_and(|end| {
                        fabric.connectors[end.peer_index]
                            .bind_port
                            .as_deref()
                            .is_some_and(|p| nvlink_ports.contains(p))
                    })
                || index.mated_end(port_ref.connector_index).is_none()
            {
                continue;
            }
            let context = RouteContext {
                source_port: port,
                target_port: "<materialized endpoint>",
            };
            trace_into(
                fabric,
                index,
                panels,
                &mut scratch,
                &connector.id,
                Some(port_ref.connector_index),
                port_ref.lane_ordinal,
                port_ref.lane_count,
                Some(&context),
                None,
            )
            .map_err(PhysicalRouteValidationError::Route)?;
            mark_traced_coverage(&scratch.steps, &mut covered_connector_ends);
        }
    } else {
        for (connection_ordinal, connection) in fabric.connections.iter().enumerate() {
            if let [segment] = connection.segment_cable_ids.as_slice() {
                if assembly_ids.contains(segment.as_str()) {
                    continue;
                }
            }
            // RT-ARCH-105 schema 2: a multi-segment leg proves its binary
            // remainder from the assembly's panel hand-over. Like a direct
            // assembly leg, it never reaches the connector-backed visitor.
            if let Some(connection_hops) = hops.get(&connection_ordinal) {
                trace_assembly_hop_remainder(
                    fabric,
                    index,
                    panels,
                    &mut scratch,
                    connection,
                    connection_hops,
                    &authored_ids,
                )
                .map_err(PhysicalRouteValidationError::Route)?;
                mark_traced_coverage(&scratch.steps, &mut covered_connector_ends);
                continue;
            }
            if nvlink_ports.contains(connection.src_path.as_str())
                && nvlink_ports.contains(connection.dst_path.as_str())
            {
                route_counts.nvlink_connections += 1;
                let ends = validate_nvlink_refinement(
                    fabric,
                    index,
                    connection,
                    &mut covered_connector_ends,
                    &mut nvlink_inventory,
                    &mut scratch,
                )
                .map_err(PhysicalRouteValidationError::Route)?;
                let route = TracedRoute::new(fabric, ends, &scratch.steps);
                validate_authored_route_membership(connection, None, &route, &authored_ids)
                    .map_err(PhysicalRouteValidationError::Route)?;
                visitor(connection_ordinal, connection, &route, index)
                    .map_err(PhysicalRouteValidationError::Visitor)?;
                continue;
            }
            let ends = trace_connection_into(fabric, index, panels, &mut scratch, connection)
                .map_err(PhysicalRouteValidationError::Route)?;
            let route = TracedRoute::new(fabric, ends, &scratch.steps);
            route_counts.non_nvlink_connections += 1;
            let panel_crossings = route
                .steps
                .iter()
                .filter(|step| matches!(step, TracedStep::PanelCross { .. }))
                .count();
            let mut cable_roles = route.steps.iter().filter_map(|step| match step {
                TracedStep::Cable { role, .. } => Some(*role),
                TracedStep::PanelCross { .. } => None,
            });
            let first = cable_roles.next();
            let second = cable_roles.next();
            let third = cable_roles.next();
            let fourth = cable_roles.next();
            if panel_crossings == 0 && first == Some(PhysicalCableRole::Direct) && second.is_none()
            {
                route_counts.direct_connections += 1;
            } else if panel_crossings == 2
                && first == Some(PhysicalCableRole::PatchSrc)
                && second == Some(PhysicalCableRole::Trunk)
                && third == Some(PhysicalCableRole::PatchDst)
                && fourth.is_none()
            {
                route_counts.through_panel_connections += 1;
            }
            mark_traced_coverage(route.steps, &mut covered_connector_ends);
            validate_authored_route_membership(connection, None, &route, &authored_ids)
                .map_err(PhysicalRouteValidationError::Route)?;
            visitor(connection_ordinal, connection, &route, index)
                .map_err(PhysicalRouteValidationError::Visitor)?;
        }
    }

    if let NvlinkRouteEvidence::MaterializedCables(cables) = evidence {
        route_counts.nvlink_connections = validate_materialized_nvlink_refinement(
            fabric,
            index,
            cables,
            &mut covered_connector_ends,
            &mut nvlink_inventory,
        )
        .map_err(PhysicalRouteValidationError::Route)?;
    }

    let required_nvlink_evidence = match evidence {
        NvlinkRouteEvidence::SourceConnections => "copper NVLink logical connection",
        NvlinkRouteEvidence::MaterializedCables(_) => "copper NVLink materialized cable witness",
    };
    // RT-ARCH-079: when several cables are orphaned, report the canonical one
    // (smallest mate key, then connector id), never the first in input order.
    let mut orphan: Option<(&str, &ConnectorDef)> = None;
    for (connector_index, connector) in fabric.connectors.iter().enumerate() {
        nvlink_inventory
            .validate_connector_complete(fabric, connector_index, required_nvlink_evidence)
            .map_err(PhysicalRouteValidationError::Route)?;
        if covered_connector_ends[connector_index] {
            continue;
        }
        let mate_key = connector
            .mate_key
            .as_deref()
            .expect("connector mate keys were validated before route coverage");
        let replaces = orphan.is_none_or(|(best_key, best)| {
            (mate_key, connector.id.to_string()) < (best_key, best.id.to_string())
        });
        if replaces {
            orphan = Some((mate_key, connector));
        }
    }
    if let Some((mate_key, connector)) = orphan {
        return Err(PhysicalRouteValidationError::Route(route_error(
            None,
            Some(&connector.id),
            panel_id(&connector.id),
            None,
            PhysicalRouteFailure::OrphanCable {
                mate_key: mate_key.to_owned(),
            },
        )));
    }

    Ok(route_counts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NvlinkEndpointRole {
    None,
    Compute,
    Gpu,
    NvSwitch,
}

impl NvlinkEndpointRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "untyped",
            Self::Compute => "compute NVLink",
            Self::Gpu => "GPU",
            Self::NvSwitch => "NVSwitch",
        }
    }
}

struct NvlinkEndpointInventory {
    role_by_connector: Vec<NvlinkEndpointRole>,
    used_by_nvlink_connection: Vec<bool>,
}

impl NvlinkEndpointInventory {
    fn build(
        context: &fabric_model::nvlink_projection::NvlinkProjectionContext<'_>,
        index: &ConnectorIndex,
    ) -> Result<Self, PhysicalRouteError> {
        let fabric = context.fabric();
        let mut inventory = Self {
            role_by_connector: vec![NvlinkEndpointRole::None; fabric.connectors.len()],
            used_by_nvlink_connection: vec![false; fabric.connectors.len()],
        };

        // Logical internal incidence declares unknown mechanical realization.
        // Validate its exact typed endpoint/owner/mode contract before deciding
        // physical coverage. An absent or malformed declaration grants nothing.
        let mut logical_only_ports = HashSet::new();
        if let Some(topology) = fabric
            .internal_topology
            .as_ref()
            .filter(|t| !t.logical_links.is_empty())
        {
            context
                .ensure_valid_topology()
                .map_err(|detail| nvlink_inventory_error(None, detail))?;
            for link in &topology.logical_links {
                for port in [&link.from_port, &link.to_port] {
                    if let Some(port_ref) = index.port_ref(&port.as_cow()) {
                        return Err(nvlink_inventory_error(
                            Some(&fabric.connectors[port_ref.connector_index].id),
                            format!("logical-only NVLink terminal '{port}' also has a physical connector"),
                        ));
                    }
                    logical_only_ports.insert(port.as_cow());
                }
            }
            for connection in &fabric.connections {
                if logical_only_ports.contains(connection.src_path.as_str())
                    || logical_only_ports.contains(connection.dst_path.as_str())
                {
                    return Err(nvlink_inventory_error(
                        None,
                        "logical-only NVLink terminal also belongs to a physical connection".into(),
                    ));
                }
            }
        }

        // Native chip exports describe supported logical terminals, including
        // unused capacity. Only an exact validated ownership binding permits
        // absent mechanics; an annotation or a missing binding is insufficient.
        // Physical ConnectionDef rows still require their connector pairs below.
        let empty_ports = BTreeMap::new();
        let native_ports = if fabric.internal_topology.is_some() {
            &context
                .nvlink_projection()
                .map_err(|detail| nvlink_inventory_error(None, detail))?
                .ports
        } else {
            &empty_ports
        };

        // A captured physical relation remains an obligation even if both its
        // current connection row and its connector pair have been removed.
        let declared_physical_ports: HashSet<_> = fabric
            .internal_topology
            .iter()
            .flat_map(|topology| &topology.fabric_links)
            .flat_map(|link| [link.from_port.as_str(), link.to_port.as_str()])
            .collect();

        // Exact vendor-required NVLink terminals persisted by the producer. A
        // listed port is a coverage obligation unless an exact logical link
        // covers it; unlisted native ports are optional capacity.
        let required_ports: HashSet<&str> = fabric
            .internal_topology
            .iter()
            .flat_map(|topology| &topology.required_nvlink_ports)
            .map(String::as_str)
            .collect();

        for compute in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| group.computes.iter()))
        {
            if usize::try_from(compute.num_nvlink_ports).ok() != Some(compute.nvlink_ports.len()) {
                return Err(nvlink_inventory_error(
                    None,
                    format!(
                        "compute '{}' declares {} NVLink ports but inventories {}",
                        compute.path,
                        compute.num_nvlink_ports,
                        compute.nvlink_ports.len()
                    ),
                ));
            }
            for port in &compute.nvlink_ports {
                inventory.record_port(
                    fabric,
                    index,
                    &port.path,
                    NvlinkEndpointRole::Compute,
                    declared_physical_ports.contains(port.path.as_str())
                        || (!logical_only_ports.contains(port.path.as_str())
                            && (required_ports.contains(port.path.as_str())
                                || !native_ports.contains_key(port.path.as_str()))),
                )?;
            }
        }

        for switch in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
        {
            let role = match fabric.auxiliary_switch_kinds.get(&switch.path) {
                Some(NodeKind::Gpu) => NvlinkEndpointRole::Gpu,
                Some(NodeKind::NvSwitch) => NvlinkEndpointRole::NvSwitch,
                _ => continue,
            };
            for port in &switch.ports {
                // Unused optional GPU/NVSwitch capacity has no physical cable
                // connector and is valid. A vendor-required terminal without
                // exact logical coverage needs its physical connector.
                let required = required_ports.contains(port.path.as_str())
                    && !logical_only_ports.contains(port.path.as_str());
                inventory.record_port(fabric, index, &port.path, role, required)?;
            }
        }

        Ok(inventory)
    }

    fn record_port(
        &mut self,
        fabric: &FabricDef,
        index: &ConnectorIndex,
        port: &str,
        role: NvlinkEndpointRole,
        required: bool,
    ) -> Result<(), PhysicalRouteError> {
        let Some(port_ref) = index.port_ref(port) else {
            if required {
                return Err(nvlink_inventory_error(
                    None,
                    format!(
                        "declared {} port '{}' has no exact physical connector",
                        role.as_str(),
                        port
                    ),
                ));
            }
            return Ok(());
        };
        let connector = &fabric.connectors[port_ref.connector_index];
        let previous = self.role_by_connector[port_ref.connector_index];
        if previous != NvlinkEndpointRole::None {
            return Err(nvlink_inventory_error(
                Some(&connector.id),
                format!(
                    "port '{}' is declared in both {} and {} inventories",
                    port,
                    previous.as_str(),
                    role.as_str()
                ),
            ));
        }
        self.role_by_connector[port_ref.connector_index] = role;
        Ok(())
    }

    fn record_pair(
        &mut self,
        fabric: &FabricDef,
        context: &RouteContext<'_>,
        source_index: usize,
        target_index: usize,
    ) -> Result<(), PhysicalRouteError> {
        // Both ends must be typed NVLink endpoints. GPU-to-NVSwitch links and
        // GPU-to-GPU bridges are both real shapes; which pairs a design may
        // use is the cable's and the chips' business, not a constant here.
        for connector_index in [source_index, target_index] {
            if self.role_by_connector[connector_index] == NvlinkEndpointRole::None {
                let connector = &fabric.connectors[connector_index];
                return Err(route_error(
                    Some(context),
                    Some(&connector.id),
                    None,
                    None,
                    PhysicalRouteFailure::InvalidNvlinkRefinement {
                        detail: format!(
                            "endpoint '{}' is not a typed NVLink endpoint",
                            connector.bind_port.as_deref().unwrap_or("<unbound>")
                        ),
                    },
                ));
            }
        }
        for connector_index in [source_index, target_index] {
            if self.used_by_nvlink_connection[connector_index] {
                let connector = &fabric.connectors[connector_index];
                return Err(route_error(
                    Some(context),
                    Some(&connector.id),
                    None,
                    None,
                    PhysicalRouteFailure::InvalidNvlinkRefinement {
                        detail: "typed endpoint refines more than one NVLink connection"
                            .to_string(),
                    },
                ));
            }
            self.used_by_nvlink_connection[connector_index] = true;
        }
        Ok(())
    }

    fn validate_connector_complete(
        &self,
        fabric: &FabricDef,
        connector_index: usize,
        required_evidence: &str,
    ) -> Result<(), PhysicalRouteError> {
        let role = self.role_by_connector[connector_index];
        if role == NvlinkEndpointRole::None || self.used_by_nvlink_connection[connector_index] {
            return Ok(());
        }
        let connector = &fabric.connectors[connector_index];
        Err(nvlink_inventory_error(
            Some(&connector.id),
            format!(
                "physically present {} port '{}' has no exact {required_evidence}",
                role.as_str(),
                connector.bind_port.as_deref().unwrap_or("<unbound>"),
            ),
        ))
    }
}

fn nvlink_inventory_error(
    connector_id: Option<&ConnectorId>,
    detail: String,
) -> PhysicalRouteError {
    route_error(
        None,
        connector_id,
        connector_id.and_then(panel_id),
        None,
        PhysicalRouteFailure::InvalidNvlinkRefinement { detail },
    )
}

fn validate_materialized_nvlink_refinement(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    cables: &[MvCable],
    covered_connector_ends: &mut [bool],
    inventory: &mut NvlinkEndpointInventory,
) -> Result<usize, PhysicalRouteError> {
    let mut nvlink_cables = 0usize;
    for cable in cables {
        if ![&cable.connector_a, &cable.connector_b].iter().any(|id| {
            index
                .by_id
                .get(id.to_string().as_str())
                .is_some_and(|&i| inventory.role_by_connector[i] != NvlinkEndpointRole::None)
        }) {
            continue;
        }
        nvlink_cables = nvlink_cables.checked_add(1).ok_or_else(|| {
            nvlink_inventory_error(
                None,
                "materialized NVLink cable count overflows usize".into(),
            )
        })?;
        let connector_a_id = cable.connector_a.to_string();
        let connector_b_id = cable.connector_b.to_string();
        let connector_a_index = index
            .by_id
            .get(connector_a_id.as_str())
            .copied()
            .ok_or_else(|| {
                nvlink_inventory_error(
                    Some(&cable.connector_a),
                    format!(
                        "materialized cable '{}' references missing connector '{}'",
                        cable.id, cable.connector_a
                    ),
                )
            })?;
        let connector_b_index = index
            .by_id
            .get(connector_b_id.as_str())
            .copied()
            .ok_or_else(|| {
                nvlink_inventory_error(
                    Some(&cable.connector_b),
                    format!(
                        "materialized cable '{}' references missing connector '{}'",
                        cable.id, cable.connector_b
                    ),
                )
            })?;
        if connector_a_index == connector_b_index {
            return Err(nvlink_inventory_error(
                Some(&cable.connector_a),
                format!(
                    "materialized cable '{}' terminates twice on connector '{}'",
                    cable.id, cable.connector_a
                ),
            ));
        }

        for (connector_id, connector_index, expected_peer) in [
            (&connector_a_id, connector_a_index, &connector_b_id),
            (&connector_b_id, connector_b_index, &connector_a_id),
        ] {
            let Some((mate_key, peer_id, strand_count)) =
                mated_end_strings(fabric, index, connector_index)
            else {
                return Err(nvlink_inventory_error(
                    Some(&fabric.connectors[connector_index].id),
                    format!(
                        "materialized cable '{}' connector '{}' has no exact mate pair",
                        cable.id, connector_id
                    ),
                ));
            };
            if mate_key != cable.mate_key
                || &peer_id != expected_peer
                || strand_count != cable.strand_count
            {
                return Err(nvlink_inventory_error(
                    Some(&fabric.connectors[connector_index].id),
                    format!(
                        "materialized cable '{}' does not match connector '{}' exact mate, peer, and strand evidence",
                        cable.id, connector_id
                    ),
                ));
            }
        }

        if covered_connector_ends[connector_a_index] || covered_connector_ends[connector_b_index] {
            return Err(nvlink_inventory_error(
                Some(&cable.connector_a),
                format!(
                    "materialized cable '{}' reuses an NVLink connector from another cable",
                    cable.id
                ),
            ));
        }

        let connector_a = &fabric.connectors[connector_a_index];
        let connector_b = &fabric.connectors[connector_b_index];
        let source_port = connector_a.bind_port.as_deref().ok_or_else(|| {
            nvlink_inventory_error(
                Some(&connector_a.id),
                format!(
                    "materialized NVLink connector '{}' has no exact typed port binding",
                    connector_a.id
                ),
            )
        })?;
        let target_port = connector_b.bind_port.as_deref().ok_or_else(|| {
            nvlink_inventory_error(
                Some(&connector_b.id),
                format!(
                    "materialized NVLink connector '{}' has no exact typed port binding",
                    connector_b.id
                ),
            )
        })?;
        let context = RouteContext {
            source_port,
            target_port,
        };
        let _ = validate_nvlink_pair(
            fabric,
            index,
            &context,
            cable.strand_count,
            cable.medium,
            "materialized cable",
            covered_connector_ends,
            inventory,
        )?;
    }
    Ok(nvlink_cables)
}

fn validate_nvlink_refinement<'fabric>(
    fabric: &'fabric FabricDef,
    index: &ConnectorIndex,
    connection: &'fabric ConnectionDef,
    covered_connector_ends: &mut [bool],
    inventory: &mut NvlinkEndpointInventory,
    scratch: &mut RouteScratch<'fabric>,
) -> Result<TracedEnds<'fabric>, PhysicalRouteError> {
    scratch.steps.clear();
    let context = RouteContext {
        source_port: &connection.src_path,
        target_port: &connection.dst_path,
    };
    let (source_index, target_index) = validate_nvlink_pair(
        fabric,
        index,
        &context,
        connection.positions,
        connection.medium,
        "logical connection",
        covered_connector_ends,
        inventory,
    )?;
    let source = &fabric.connectors[source_index];
    let target = &fabric.connectors[target_index];
    source
        .mate_key
        .as_ref()
        .expect("validated NVLink pair has one exact mate key");
    let length = exact_authored_pair_length(source, target).map_err(|error| {
        route_error(
            Some(&context),
            Some(&source.id),
            panel_id(&source.id),
            None,
            PhysicalRouteFailure::InvalidCableLength {
                detail: error.to_string(),
            },
        )
    })?;
    scratch.steps.push(TracedStep::Cable {
        connector_a: source_index,
        connector_b: target_index,
        cable_ordinal: index.cable_ordinal_by_connector[source_index],
        role: PhysicalCableRole::Direct,
        strand_count: connection.positions,
        position_map: None,
        length,
        medium: connection.medium,
        lane_a: 0,
        lane_b: 0,
        lane_mode: false,
    });
    Ok(TracedEnds {
        start_port: Some(&connection.src_path),
        end_port: &connection.dst_path,
        strands: connection.positions,
        medium: connection.medium,
    })
}

fn validate_nvlink_pair(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    context: &RouteContext<'_>,
    strands: u16,
    medium: CableMedium,
    evidence_label: &str,
    covered_connector_ends: &mut [bool],
    inventory: &mut NvlinkEndpointInventory,
) -> Result<(usize, usize), PhysicalRouteError> {
    let invalid = |connector_id: Option<&ConnectorId>, detail: String| {
        route_error(
            Some(context),
            connector_id,
            connector_id.and_then(panel_id),
            None,
            PhysicalRouteFailure::InvalidNvlinkRefinement { detail },
        )
    };

    let source_id = ConnectorId::direct_for_pair(&context.source_port, &context.target_port);
    let target_id = ConnectorId::direct_for_pair(&context.target_port, &context.source_port);
    let source_index = index
        .port_ref(context.source_port)
        .map(|port_ref| port_ref.connector_index)
        .ok_or_else(|| {
            invalid(
                Some(&source_id),
                format!(
                    "missing canonical source connector for '{}'",
                    context.source_port
                ),
            )
        })?;
    let target_index = index
        .port_ref(context.target_port)
        .map(|port_ref| port_ref.connector_index)
        .ok_or_else(|| {
            invalid(
                Some(&target_id),
                format!(
                    "missing canonical target connector for '{}'",
                    context.target_port
                ),
            )
        })?;
    let source = &fabric.connectors[source_index];
    let target = &fabric.connectors[target_index];

    for (connector, expected_id, expected_port) in [
        (source, &source_id, context.source_port),
        (target, &target_id, context.target_port),
    ] {
        let authored_pair = source.authored_cable_id.is_some()
            && source.authored_cable_id == target.authored_cable_id;
        if !authored_pair && &connector.id != expected_id {
            return Err(invalid(
                Some(&connector.id),
                format!(
                    "connector ID is '{}'; expected canonical direct ID '{}'",
                    connector.id, expected_id
                ),
            ));
        }
        if connector.bind_port.as_deref() != Some(expected_port) {
            return Err(invalid(
                Some(&connector.id),
                format!(
                    "connector binds {:?}; expected exact port '{}'",
                    connector.bind_port, expected_port
                ),
            ));
        }
        if connector.medium != Some(medium) {
            return Err(invalid(
                Some(&connector.id),
                format!(
                    "connector medium is {:?}; {evidence_label} declares {medium:?}",
                    connector.medium
                ),
            ));
        }
    }

    // ConnectorIndex construction has already proved every mate-key group has
    // exactly two ends, so equality here proves these canonical ends are each
    // other's peer without interpreting the opaque key itself.
    if source.mate_key != target.mate_key {
        return Err(invalid(
            Some(&source_id),
            "canonical connector ends do not form one exact two-ended mate pair".to_string(),
        ));
    }
    // ConnectorIndex also proved both ends share one catalog profile, so the
    // cable's strand count is the capacity of either end's connector.
    for (connector_index, connector) in [(source_index, source), (target_index, target)] {
        let capacity = index.mated_end(connector_index).map(|end| end.strands);
        if capacity != Some(strands) {
            return Err(invalid(
                Some(&connector.id),
                format!(
                    "{evidence_label} declares {strands} strands; connector '{}' ({}) carries {}",
                    connector.id,
                    connector.connector_type,
                    capacity.map_or_else(|| "no mated cable".to_string(), |c| c.to_string())
                ),
            ));
        }
    }
    if covered_connector_ends[source_index] || covered_connector_ends[target_index] {
        return Err(invalid(
            Some(&source_id),
            "mate pair refines more than one logical connection".to_string(),
        ));
    }
    inventory.record_pair(fabric, context, source_index, target_index)?;
    covered_connector_ends[source_index] = true;
    covered_connector_ends[target_index] = true;
    Ok((source_index, target_index))
}

/// Borrowed mate key, rendered peer identity, and strand count for one
/// indexed connector end. The peer string is rendered only for exact
/// comparison against a materialized row, never retained in the index.
fn mated_end_strings<'a>(
    fabric: &'a FabricDef,
    index: &ConnectorIndex,
    connector_index: usize,
) -> Option<(&'a str, String, u16)> {
    let end = index.mated_end(connector_index)?;
    let mate_key = fabric.connectors[connector_index]
        .mate_key
        .as_deref()
        .expect("indexed mated connector carries its mate key");
    Some((
        mate_key,
        fabric.connectors[end.peer_index].id.to_string(),
        end.strands,
    ))
}

fn validate_unambiguous_logical_endpoints(
    fabric: &FabricDef,
    index: &ConnectorIndex,
) -> Result<(), PhysicalRouteError> {
    // RT-ARCH-079: one flat borrowed (port, incidence order) record per
    // logical endpoint, sorted and merged. Runs are visited in ascending port
    // order (the previous BTree order) and the first incidence in each run is
    // the first connection the previous per-port vector held.
    let nvlink_ports = fabric.nvlink_port_paths();
    let mut incidences: Vec<(&str, usize)> = Vec::with_capacity(2 * fabric.connections.len());
    for (connection_index, connection) in fabric.connections.iter().enumerate() {
        if nvlink_ports.contains(connection.src_path.as_str())
            && nvlink_ports.contains(connection.dst_path.as_str())
        {
            continue;
        }
        incidences.push((connection.src_path.as_str(), 2 * connection_index));
        incidences.push((connection.dst_path.as_str(), 2 * connection_index + 1));
    }
    incidences.sort_unstable();

    let mut run_start = 0usize;
    while run_start < incidences.len() {
        let port = incidences[run_start].0;
        let mut run_end = run_start + 1;
        while run_end < incidences.len() && incidences[run_end].0 == port {
            run_end += 1;
        }
        let peer_count = run_end - run_start;
        let run = &incidences[run_start..run_end];
        run_start = run_end;
        if peer_count <= 1 {
            continue;
        }
        // RT-ARCH-079: name the canonical competing connection (smallest
        // source then target path), independent of authored connection order.
        let connection = run
            .iter()
            .map(|&(_, incidence)| &fabric.connections[incidence / 2])
            .min_by(|left, right| {
                (left.src_path.as_str(), left.dst_path.as_str())
                    .cmp(&(right.src_path.as_str(), right.dst_path.as_str()))
            })
            .expect("a port run has at least one incidence");
        let context = RouteContext {
            source_port: &connection.src_path,
            target_port: &connection.dst_path,
        };
        let port_ref = index.port_ref(port);
        let connector =
            port_ref.and_then(|port_ref| fabric.connectors.get(port_ref.connector_index));
        return Err(route_error(
            Some(&context),
            connector.map(|connector| &connector.id),
            connector.and_then(|connector| panel_id(&connector.id)),
            port_ref.map(|port_ref| port_ref.lane_ordinal),
            PhysicalRouteFailure::AmbiguousLogicalEndpoint {
                port: port.to_string(),
                peer_count,
            },
        ));
    }

    Ok(())
}

/// Trace one authored logical connection using a diagnostic connector index.
///
/// Builds and validates the panel index for this one call; a caller that traces many routes
/// builds one [`DiagnosticRouteTracer`] instead.
pub fn diagnose_physical_route_for_connection(
    index: &DiagnosticConnectorIndex,
    connection_index: usize,
) -> Result<DiagnosticPhysicalRoute, PhysicalRouteError> {
    DiagnosticRouteTracer::new(index)?.connection(connection_index)
}

/// Traces many routes over one diagnostic connector index with one validated panel index
/// (RT-ARCH-760). Each `diagnose_physical_route_*` function builds and validates that index on
/// every call, which is quadratic over a viewer's thousands of endpoint paths.
pub struct DiagnosticRouteTracer<'a> {
    index: &'a DiagnosticConnectorIndex,
    tracer: RouteTracer<'a>,
}

impl<'a> DiagnosticRouteTracer<'a> {
    pub fn new(index: &'a DiagnosticConnectorIndex) -> Result<Self, PhysicalRouteError> {
        Ok(Self {
            index,
            tracer: RouteTracer::new(
                index.fabric_for_diagnostic_rendering(),
                index.index_for_diagnostic_rendering(),
            )?,
        })
    }

    fn wrap(&self, route: PhysicalRoute) -> DiagnosticPhysicalRoute {
        DiagnosticPhysicalRoute {
            route,
            profile_status: self.index.connector_profile_status(),
        }
    }

    pub fn connection(
        &self,
        connection_index: usize,
    ) -> Result<DiagnosticPhysicalRoute, PhysicalRouteError> {
        let fabric = self.tracer.fabric;
        let connection = fabric.connections.get(connection_index).ok_or_else(|| {
            route_error(
                None,
                None,
                None,
                None,
                PhysicalRouteFailure::DiagnosticConnectionOutOfRange {
                    connection_index,
                    connection_count: fabric.connections.len(),
                },
            )
        })?;
        self.tracer
            .connection(connection)
            .map(|route| self.wrap(route))
    }

    pub fn port(&self, port: &str) -> Result<Option<DiagnosticPhysicalRoute>, PhysicalRouteError> {
        Ok(self.tracer.port(port)?.map(|route| self.wrap(route)))
    }

    pub fn from_connector(
        &self,
        start_connector_id: &ConnectorId,
        start_lane_ordinal: u32,
        start_lane_count: u32,
    ) -> Result<DiagnosticPhysicalRoute, PhysicalRouteError> {
        self.tracer
            .from_connector(start_connector_id, start_lane_ordinal, start_lane_count)
            .map(|route| self.wrap(route))
    }
}

/// One validated panel index and one port-to-connection map over a fabric and its connector
/// index, shared by every route traced through it.
pub(crate) struct RouteTracer<'a> {
    fabric: &'a FabricDef,
    index: &'a ConnectorIndex,
    panels: PanelLookupIndex<'a>,
    port_connections: std::cell::OnceCell<HashMap<&'a str, Vec<usize>>>,
}

impl<'a> RouteTracer<'a> {
    pub(crate) fn new(
        fabric: &'a FabricDef,
        index: &'a ConnectorIndex,
    ) -> Result<Self, PhysicalRouteError> {
        Ok(Self {
            fabric,
            index,
            panels: PanelLookupIndex::build(&fabric.panels, &fabric.connectors)?,
            port_connections: std::cell::OnceCell::new(),
        })
    }

    pub(crate) fn connection(
        &self,
        connection: &ConnectionDef,
    ) -> Result<PhysicalRoute, PhysicalRouteError> {
        trace_physical_route_for_connection_indexed(
            self.fabric,
            self.index,
            &self.panels,
            connection,
        )
    }

    pub(crate) fn port(&self, port: &str) -> Result<Option<PhysicalRoute>, PhysicalRouteError> {
        let by_port = self.port_connections.get_or_init(|| {
            let mut by_port: HashMap<&str, Vec<usize>> = HashMap::new();
            for (ordinal, connection) in self.fabric.connections.iter().enumerate() {
                by_port
                    .entry(connection.src_path.as_str())
                    .or_default()
                    .push(ordinal);
                if connection.dst_path != connection.src_path {
                    by_port
                        .entry(connection.dst_path.as_str())
                        .or_default()
                        .push(ordinal);
                }
            }
            by_port
        });
        let connections: Vec<&ConnectionDef> = by_port
            .get(port)
            .into_iter()
            .flatten()
            .map(|ordinal| &self.fabric.connections[*ordinal])
            .collect();
        trace_physical_route_for_port_indexed(
            self.fabric,
            self.index,
            &self.panels,
            port,
            connections,
        )
    }

    pub(crate) fn from_connector(
        &self,
        start_connector_id: &ConnectorId,
        start_lane_ordinal: u32,
        start_lane_count: u32,
    ) -> Result<PhysicalRoute, PhysicalRouteError> {
        trace_from_connector(
            self.fabric,
            self.index,
            &self.panels,
            start_connector_id,
            start_lane_ordinal,
            start_lane_count,
            None,
            None,
        )
    }
}

#[cfg(test)]
fn trace_physical_route_for_port(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    port: &str,
) -> Result<Option<PhysicalRoute>, PhysicalRouteError> {
    RouteTracer::new(fabric, index)?.port(port)
}

#[cfg(test)]
fn trace_physical_route_for_connection(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    connection: &ConnectionDef,
) -> Result<PhysicalRoute, PhysicalRouteError> {
    RouteTracer::new(fabric, index)?.connection(connection)
}

fn trace_physical_route_for_connection_indexed(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'_>,
    connection: &ConnectionDef,
) -> Result<PhysicalRoute, PhysicalRouteError> {
    let mut scratch = RouteScratch::default();
    let ends = trace_connection_into(fabric, index, panels, &mut scratch, connection)?;
    Ok(TracedRoute::new(fabric, ends, &scratch.steps).to_owned_route())
}

/// Trace one authored logical connection into `scratch` (RT-ARCH-079).
fn trace_connection_into<'fabric>(
    fabric: &'fabric FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'fabric>,
    scratch: &mut RouteScratch<'fabric>,
    connection: &ConnectionDef,
) -> Result<TracedEnds<'fabric>, PhysicalRouteError> {
    let context = RouteContext {
        source_port: &connection.src_path,
        target_port: &connection.dst_path,
    };
    let start = find_start_connector(connection, index).ok_or_else(|| {
        route_error(
            Some(&context),
            None,
            None,
            None,
            PhysicalRouteFailure::MissingSourceConnector {
                port: connection.src_path.clone(),
            },
        )
    })?;
    let start_connector = fabric
        .connectors
        .get(start.connector_index)
        .ok_or_else(|| {
            route_error(
                Some(&context),
                None,
                None,
                Some(start.lane_ordinal),
                PhysicalRouteFailure::MissingIndexedConnector,
            )
        })?;
    let actual_start_port =
        index.logical_port_for_connector(start.connector_index, start.lane_ordinal, fabric);
    if actual_start_port != Some(connection.src_path.as_str()) {
        return Err(route_error(
            Some(&context),
            Some(&start_connector.id),
            panel_id(&start_connector.id),
            Some(start.lane_ordinal),
            PhysicalRouteFailure::UnexpectedEndpoint {
                actual: actual_start_port.unwrap_or("<unbound>").to_string(),
                expected: connection.src_path.clone(),
            },
        ));
    }
    let route = trace_into(
        fabric,
        index,
        panels,
        scratch,
        &start_connector.id,
        Some(start.connector_index),
        start.lane_ordinal,
        start.lane_count,
        Some(&context),
        Some(&connection.dst_path),
    )?;
    assign_authored_patch_roles(&mut scratch.steps, &route, connection);
    if route.strands != connection.positions {
        return Err(route_error(
            Some(&context),
            Some(&start_connector.id),
            panel_id(&start_connector.id),
            Some(start.lane_ordinal),
            PhysicalRouteFailure::StrandMismatch {
                actual: route.strands,
                expected: connection.positions,
            },
        ));
    }
    if route.medium != connection.medium {
        return Err(route_error(
            Some(&context),
            Some(&start_connector.id),
            panel_id(&start_connector.id),
            Some(start.lane_ordinal),
            PhysicalRouteFailure::MediumMismatch {
                actual: route.medium,
                expected: connection.medium,
            },
        ));
    }
    Ok(route)
}

/// Trace a logical port using a diagnostic connector index.
///
/// Unconnected ports return `Ok(None)`; a started but incomplete route errors. Builds the
/// panel index for this one call; use a [`DiagnosticRouteTracer`] to trace many ports.
pub fn diagnose_physical_route_for_port(
    index: &DiagnosticConnectorIndex,
    port: &str,
) -> Result<Option<DiagnosticPhysicalRoute>, PhysicalRouteError> {
    DiagnosticRouteTracer::new(index)?.port(port)
}

fn trace_physical_route_for_port_indexed(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'_>,
    port: &str,
    connections: Vec<&ConnectionDef>,
) -> Result<Option<PhysicalRoute>, PhysicalRouteError> {
    let peer_port = connections.first().map(|connection| {
        if connection.src_path == port {
            connection.dst_path.as_str()
        } else {
            connection.src_path.as_str()
        }
    });
    let context = RouteContext {
        source_port: port,
        target_port: peer_port.unwrap_or("<materialized endpoint>"),
    };
    let Some(port_ref) = index.port_ref(port) else {
        if connections.is_empty() {
            return Ok(None);
        }
        return Err(route_error(
            Some(&context),
            None,
            None,
            None,
            PhysicalRouteFailure::MissingSourceConnector {
                port: port.to_string(),
            },
        ));
    };
    let Some(connector) = fabric.connectors.get(port_ref.connector_index) else {
        return Err(route_error(
            Some(&context),
            None,
            None,
            Some(port_ref.lane_ordinal),
            PhysicalRouteFailure::MissingIndexedConnector,
        ));
    };
    if connections.len() > 1 {
        return Err(route_error(
            Some(&context),
            Some(&connector.id),
            panel_id(&connector.id),
            Some(port_ref.lane_ordinal),
            PhysicalRouteFailure::AmbiguousLogicalEndpoint {
                port: port.to_string(),
                peer_count: connections.len(),
            },
        ));
    }
    if index.mated_end(port_ref.connector_index).is_none() {
        if connections.is_empty() {
            return Ok(None);
        }
        return Err(route_error(
            Some(&context),
            Some(&connector.id),
            panel_id(&connector.id),
            Some(port_ref.lane_ordinal),
            PhysicalRouteFailure::MissingMateCable,
        ));
    }
    let mut scratch = RouteScratch::default();
    let ends = trace_into(
        fabric,
        index,
        panels,
        &mut scratch,
        &connector.id,
        Some(port_ref.connector_index),
        port_ref.lane_ordinal,
        port_ref.lane_count,
        Some(&context),
        peer_port,
    )?;
    if let Some(connection) = connections.first() {
        assign_authored_patch_roles(&mut scratch.steps, &ends, connection);
    }
    Ok(Some(
        TracedRoute::new(fabric, ends, &scratch.steps).to_owned_route(),
    ))
}

/// Trace a connector/lane for diagnostic topology rendering.
///
/// It never returns a partial route. Multi-lane traversal requires exact
/// `TransceiverDef.connector_lane_ports` evidence in `index`.
pub fn diagnose_physical_route_from_connector(
    index: &DiagnosticConnectorIndex,
    start_connector_id: &ConnectorId,
    start_lane_ordinal: u32,
    start_lane_count: u32,
) -> Result<DiagnosticPhysicalRoute, PhysicalRouteError> {
    DiagnosticRouteTracer::new(index)?.from_connector(
        start_connector_id,
        start_lane_ordinal,
        start_lane_count,
    )
}

/// Trace a connector/lane inside a source-local proof boundary.
#[cfg(test)]
pub(crate) fn trace_physical_route_from_connector(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    start_connector_id: &ConnectorId,
    start_lane_ordinal: u32,
    start_lane_count: u32,
) -> Result<PhysicalRoute, PhysicalRouteError> {
    let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)?;
    trace_from_connector(
        fabric,
        index,
        &panels,
        start_connector_id,
        start_lane_ordinal,
        start_lane_count,
        None,
        None,
    )
}

fn connector_active_geometry<'index>(
    index: &'index ConnectorIndex,
    connector: &ConnectorDef,
    connection: Option<&RouteContext<'_>>,
    lane_ordinal: u32,
) -> Result<&'index ConnectorSpec, PhysicalRouteError> {
    index
        .connector_profile(&connector.connector_type)
        .ok_or_else(|| {
            route_error(
                connection,
                Some(&connector.id),
                panel_id(&connector.id),
                Some(lane_ordinal),
                PhysicalRouteFailure::MissingActivePairProfile {
                    connector_type: connector.connector_type.clone(),
                },
            )
        })
}

fn require_active_pair(
    index: &ConnectorIndex,
    connector: &ConnectorDef,
    lane_ordinal: u32,
    connection: Option<&RouteContext<'_>>,
) -> Result<(), PhysicalRouteError> {
    let profile = connector_active_geometry(index, connector, connection, lane_ordinal)?;
    if profile.active_pairs.get(lane_ordinal as usize).is_none() {
        return Err(route_error(
            connection,
            Some(&connector.id),
            panel_id(&connector.id),
            Some(lane_ordinal),
            PhysicalRouteFailure::LaneOutOfRange {
                lane_count: u32::try_from(profile.active_pairs.len())
                    .expect("connector active-pair population fits u32"),
            },
        ));
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static BINARY_MAP_RECORD_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn binary_map_records_equal(
    indexed: Option<&fabric_model::binary_cable_map::BinaryCablePositionMap>,
    source: Option<&fabric_model::binary_cable_map::BinaryCablePositionMap>,
) -> bool {
    #[cfg(test)]
    if indexed.is_some() || source.is_some() {
        BINARY_MAP_RECORD_COMPARISONS.with(|count| count.set(count.get() + 1));
    }
    indexed == source
}

// Public diagnostic contexts own an immutable fabric/index pair; construction
// validates complete map shape and ownership once. Raw crate-private tracing
// proves the encountered route, so check each used owner's exact snapshot here
// rather than rescan every unrelated manufactured part for every lane.
/// Reusable traversal storage (RT-ARCH-079). One instance serves every route
/// of a validation pass: each trace clears it and keeps its capacity, so a
/// successful trace allocates nothing once the longest route has been seen.
#[derive(Default)]
struct RouteScratch<'fabric> {
    steps: Vec<TracedStep<'fabric>>,
    visited: HashSet<(usize, u32)>,
}

/// One traced step held in [`RouteScratch`]: connector ordinals into the
/// traced fabric instead of owned identities. [`TracedRoute::to_owned_route`]
/// renders the exact owned [`PhysicalRouteSegment`] for diagnostics.
#[derive(Debug)]
pub(crate) enum TracedStep<'fabric> {
    Cable {
        connector_a: usize,
        connector_b: usize,
        cable_ordinal: u32,
        role: PhysicalCableRole,
        strand_count: u16,
        position_map: Option<BinaryCableTraversal>,
        length: Option<fabric_model::Length>,
        medium: CableMedium,
        /// The lane ordinal on each cable end, and whether the route is lane granular.
        lane_a: u32,
        lane_b: u32,
        lane_mode: bool,
    },
    PanelCross {
        panel: &'fabric PatchPanelDef,
        connector_a: usize,
        connector_b: usize,
        /// The synthesized opposite-face identity, kept only when the face
        /// was resolved by rendered identity rather than by its occupant.
        connector_b_id: Option<ConnectorId>,
        lane_ordinal: u32,
        mapped_lane_ordinal: u32,
        front: TracedFace,
        back: TracedFace,
        medium: CableMedium,
    },
}

/// One side-labeled panel-crossing face by connector ordinal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TracedFace {
    connector: usize,
    position: u32,
    position_capacity: u32,
    active_pairs: u32,
    lane_ordinal: u32,
}

/// Route-level facts of one completed trace; its steps live in the scratch.
#[derive(Debug, Clone, Copy)]
struct TracedEnds<'fabric> {
    start_port: Option<&'fabric str>,
    end_port: &'fabric str,
    strands: u16,
    medium: CableMedium,
}

/// A completed, validated route borrowed from the fabric and the traversal
/// scratch. It owns nothing; [`Self::to_owned_route`] produces the owned
/// diagnostic representation byte for byte.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TracedRoute<'scratch, 'fabric> {
    fabric: &'fabric FabricDef,
    start_port: Option<&'fabric str>,
    end_port: &'fabric str,
    pub(crate) strands: u16,
    pub(crate) medium: CableMedium,
    pub(crate) steps: &'scratch [TracedStep<'fabric>],
}

impl<'scratch, 'fabric> TracedRoute<'scratch, 'fabric> {
    fn new(
        fabric: &'fabric FabricDef,
        ends: TracedEnds<'fabric>,
        steps: &'scratch [TracedStep<'fabric>],
    ) -> Self {
        Self {
            fabric,
            start_port: ends.start_port,
            end_port: ends.end_port,
            strands: ends.strands,
            medium: ends.medium,
            steps,
        }
    }

    fn mate_key(&self, connector_index: usize) -> &'fabric str {
        self.fabric.connectors[connector_index]
            .mate_key
            .as_deref()
            .expect("traced cable connector carries its mate key")
    }

    /// Mate keys of the traced cables in route order.
    fn cable_mate_keys(&self) -> impl Iterator<Item = &'fabric str> + '_ {
        self.steps.iter().filter_map(|step| match step {
            TracedStep::Cable { connector_a, .. } => Some(self.mate_key(*connector_a)),
            TracedStep::PanelCross { .. } => None,
        })
    }

    fn cable_segment(
        &self,
        step: &TracedStep<'fabric>,
    ) -> Option<ValidatedPhysicalCableSegment<'fabric>> {
        match step {
            TracedStep::Cable {
                connector_a,
                connector_b,
                cable_ordinal,
                role,
                length,
                lane_a,
                lane_b,
                lane_mode,
                ..
            } => Some(ValidatedPhysicalCableSegment {
                cable_ordinal: *cable_ordinal,
                mate_key: self.mate_key(*connector_a),
                role: *role,
                length: *length,
                connector_type_in: self.fabric.connectors[*connector_a].connector_type.as_str(),
                connector_type_out: self.fabric.connectors[*connector_b].connector_type.as_str(),
                lane_in: *lane_a,
                lane_out: *lane_b,
                lane_evidenced: *lane_mode,
            }),
            TracedStep::PanelCross { .. } => None,
        }
    }

    fn cable_segments(&self) -> impl Iterator<Item = ValidatedPhysicalCableSegment<'fabric>> + '_ {
        self.steps
            .iter()
            .filter_map(|step| self.cable_segment(step))
    }

    fn route_steps(&self) -> impl Iterator<Item = ValidatedPhysicalRouteStep<'fabric>> + '_ {
        self.steps.iter().map(|step| match step {
            TracedStep::Cable { .. } => ValidatedPhysicalRouteStep::Cable(
                self.cable_segment(step)
                    .expect("a cable step is a cable segment"),
            ),
            TracedStep::PanelCross {
                panel,
                front,
                back,
                connector_a,
                lane_ordinal,
                mapped_lane_ordinal,
                ..
            } => ValidatedPhysicalRouteStep::PanelCross {
                lane_in: *lane_ordinal,
                lane_out: *mapped_lane_ordinal,
                entered_front: front.connector == *connector_a,
                panel_id: panel.id.as_str(),
                front_connector_type: self.fabric.connectors[front.connector]
                    .connector_type
                    .as_str(),
                back_connector_type: self.fabric.connectors[back.connector]
                    .connector_type
                    .as_str(),
            },
        })
    }

    /// Render the exact owned route for diagnostic callers.
    fn to_owned_route(&self) -> PhysicalRoute {
        let connectors = &self.fabric.connectors;
        let face = |face: &TracedFace| PanelCrossFace {
            connector: connectors[face.connector].id.clone(),
            position: face.position,
            connector_type: connectors[face.connector].connector_type.clone(),
            position_capacity: face.position_capacity,
            active_pairs: face.active_pairs,
            lane_ordinal: face.lane_ordinal,
        };
        let segments = self
            .steps
            .iter()
            .map(|step| match step {
                TracedStep::Cable {
                    connector_a,
                    connector_b,
                    cable_ordinal,
                    role,
                    strand_count,
                    position_map,
                    length,
                    medium,
                    ..
                } => PhysicalRouteSegment::Cable {
                    mate_key: self.mate_key(*connector_a).to_string(),
                    cable_ordinal: *cable_ordinal,
                    role: *role,
                    connector_a: connectors[*connector_a].id.clone(),
                    connector_b: connectors[*connector_b].id.clone(),
                    strand_count: *strand_count,
                    position_map: position_map.clone(),
                    length: *length,
                    connector_type: connectors[*connector_a].connector_type.clone(),
                    medium: *medium,
                },
                TracedStep::PanelCross {
                    panel,
                    connector_a,
                    connector_b,
                    connector_b_id,
                    lane_ordinal,
                    mapped_lane_ordinal,
                    front,
                    back,
                    medium,
                } => PhysicalRouteSegment::PanelCross {
                    panel_id: panel.id.clone(),
                    connector_a: connectors[*connector_a].id.clone(),
                    connector_b: connector_b_id
                        .clone()
                        .unwrap_or_else(|| connectors[*connector_b].id.clone()),
                    lane_ordinal: *lane_ordinal,
                    mapped_lane_ordinal: *mapped_lane_ordinal,
                    front: face(front),
                    back: face(back),
                    medium: *medium,
                },
            })
            .collect();
        PhysicalRoute {
            start_port: self.start_port.map(str::to_string),
            end_port: self.end_port.to_string(),
            strands: self.strands,
            medium: self.medium,
            first_mate_key: self
                .cable_mate_keys()
                .next()
                .expect("a completed route has a first cable")
                .to_string(),
            segments,
        }
    }
}

/// Mark both ends of every traced cable as covered.
fn mark_traced_coverage(steps: &[TracedStep<'_>], covered_connector_ends: &mut [bool]) {
    for step in steps {
        if let TracedStep::Cable {
            connector_a,
            connector_b,
            ..
        } = step
        {
            covered_connector_ends[*connector_a] = true;
            covered_connector_ends[*connector_b] = true;
        }
    }
}

/// Trace one connector/lane into `scratch` (RT-ARCH-079).
///
/// `start_index` is the start connector's ordinal when the caller already
/// holds it; otherwise it is resolved from `start_connector_id`. A successful
/// trace allocates nothing beyond the reused scratch capacity.
#[allow(clippy::too_many_arguments)]
fn trace_into<'fabric>(
    fabric: &'fabric FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'fabric>,
    scratch: &mut RouteScratch<'fabric>,
    start_connector_id: &ConnectorId,
    start_index: Option<usize>,
    start_lane_ordinal: u32,
    start_lane_count: u32,
    connection: Option<&RouteContext<'_>>,
    expected_end_port: Option<&str>,
) -> Result<TracedEnds<'fabric>, PhysicalRouteError> {
    trace_into_with(
        fabric,
        index,
        panels,
        scratch,
        start_connector_id,
        start_index,
        start_lane_ordinal,
        start_lane_count,
        None,
        connection,
        expected_end_port,
    )
}

/// [`trace_into`] for a start connector whose lane face is declared by the caller:
/// `declared_lanes` is the lane count of the face the start connector is plugged into when the
/// index holds no lane evidence for it, as at the handover face of a cable assembly (the panel
/// face the assembly's common end meets, RT-ARCH-1004).
#[allow(clippy::too_many_arguments)]
fn trace_into_with<'fabric>(
    fabric: &'fabric FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'fabric>,
    scratch: &mut RouteScratch<'fabric>,
    start_connector_id: &ConnectorId,
    start_index: Option<usize>,
    start_lane_ordinal: u32,
    start_lane_count: u32,
    declared_lanes: Option<u32>,
    connection: Option<&RouteContext<'_>>,
    expected_end_port: Option<&str>,
) -> Result<TracedEnds<'fabric>, PhysicalRouteError> {
    scratch.steps.clear();
    scratch.visited.clear();
    if start_lane_count == 0 {
        return Err(route_error(
            connection,
            Some(start_connector_id),
            panel_id(start_connector_id),
            Some(start_lane_ordinal),
            PhysicalRouteFailure::InvalidLaneCount {
                lane_count: start_lane_count,
            },
        ));
    }
    if start_lane_ordinal >= start_lane_count {
        return Err(route_error(
            connection,
            Some(start_connector_id),
            panel_id(start_connector_id),
            Some(start_lane_ordinal),
            PhysicalRouteFailure::LaneOutOfRange {
                lane_count: start_lane_count,
            },
        ));
    }

    let start_index = match start_index {
        Some(start_index) => start_index,
        None => index
            .by_id
            .get(start_connector_id.to_string().as_str())
            .copied()
            .ok_or_else(|| {
                route_error(
                    connection,
                    Some(start_connector_id),
                    panel_id(start_connector_id),
                    Some(start_lane_ordinal),
                    PhysicalRouteFailure::MissingIndexedConnector,
                )
            })?,
    };
    let start_connector = &fabric.connectors[start_index];
    let evidence = index
        .lane_count_for_connector(start_index, fabric)
        .or_else(|| {
            declared_lanes
                .filter(|lanes| *lanes > 1)
                .and_then(|lanes| usize::try_from(lanes).ok())
        });
    let lane_mode = match evidence {
        Some(evidenced_lanes) => {
            let active_pairs = u32::try_from(
                connector_active_geometry(index, start_connector, connection, start_lane_ordinal)?
                    .active_pairs
                    .len(),
            )
            .expect("connector active-pair population fits u32");
            let evidenced_lanes = u32::try_from(evidenced_lanes).map_err(|_| {
                route_error(
                    connection,
                    Some(start_connector_id),
                    panel_id(start_connector_id),
                    Some(start_lane_ordinal),
                    PhysicalRouteFailure::InvalidLaneCount {
                        lane_count: start_lane_count,
                    },
                )
            })?;
            if start_lane_count != evidenced_lanes || evidenced_lanes != active_pairs {
                return Err(route_error(
                    connection,
                    Some(start_connector_id),
                    panel_id(start_connector_id),
                    Some(start_lane_ordinal),
                    PhysicalRouteFailure::LaneProfileMismatch {
                        lane_count: evidenced_lanes,
                        active_pairs,
                    },
                ));
            }
            require_active_pair(index, start_connector, start_lane_ordinal, connection)?;
            true
        }
        None => {
            if start_lane_count != 1 || start_lane_ordinal != 0 {
                return Err(route_error(
                    connection,
                    Some(start_connector_id),
                    panel_id(start_connector_id),
                    Some(start_lane_ordinal),
                    PhysicalRouteFailure::MissingLaneFaceEvidence,
                ));
            }
            false
        }
    };
    let start_port = index.logical_port_for_connector(start_index, start_lane_ordinal, fabric);
    // The identity reported for the current connector: the caller's start
    // identity, then each crossed face's identity.
    let mut current_label: std::borrow::Cow<'_, ConnectorId> =
        std::borrow::Cow::Borrowed(start_connector_id);
    let mut current_index = start_index;
    let mut current_lane_ordinal = start_lane_ordinal;
    let mut first_strands = None;
    let mut first_medium = None;

    loop {
        let current_id: &ConnectorId = &current_label;
        if !scratch
            .visited
            .insert((current_index, current_lane_ordinal))
        {
            return Err(route_error(
                connection,
                Some(current_id),
                panel_id(current_id),
                Some(current_lane_ordinal),
                PhysicalRouteFailure::Cycle,
            ));
        }

        let current = &fabric.connectors[current_index];
        // RT-ARCH-079: ordinal peer evidence. The peer ordinal is produced by
        // exact pairing over the same indexed slice, so it always resolves.
        let mated_end = index.mated_end(current_index).ok_or_else(|| {
            route_error(
                connection,
                Some(current_id),
                panel_id(current_id),
                Some(current_lane_ordinal),
                PhysicalRouteFailure::MissingMateCable,
            )
        })?;
        current
            .mate_key
            .as_ref()
            .expect("indexed mated connector carries its mate key");
        let strands = &mated_end.strands;
        let peer_index = mated_end.peer_index;
        let peer = &fabric.connectors[peer_index];
        let cable_ordinal = index.cable_ordinal_by_connector[current_index];
        debug_assert_ne!(cable_ordinal, u32::MAX);
        debug_assert_eq!(
            cable_ordinal, index.cable_ordinal_by_connector[peer_index],
            "mated connector endpoints must share one exact cable ordinal",
        );
        let owner = current.authored_cable_id.as_deref();
        let source_map = owner.and_then(|id| fabric.binary_cable_position_maps.get(id));
        let indexed_map = owner.and_then(|id| index.binary_cable_position_maps.get(id));
        if !binary_map_records_equal(indexed_map, source_map) {
            return Err(binary_map_route_error(
                connection,
                "physical route index has stale binary position maps".into(),
            ));
        }
        let from_lane_ordinal = current_lane_ordinal;
        let position_map = if let Some(mapping) = source_map {
            if !lane_mode {
                return Err(binary_map_route_error(
                    connection,
                    "mapped cable traversal requires explicit active-lane evidence".into(),
                ));
            }
            let mapped = mapping
                .lane_from(&current.id, current_lane_ordinal as usize)
                .map_err(|detail| binary_map_route_error(connection, detail))?
                as u32;
            let profile =
                connector_active_geometry(index, current, connection, current_lane_ordinal)?;
            let pair = profile
                .active_pairs
                .get(current_lane_ordinal as usize)
                .ok_or_else(|| {
                    binary_map_route_error(connection, "mapped cable lane out of range".into())
                })?;
            let from_positions = [u16::from(pair.tx_position), u16::from(pair.rx_position)];
            let to_positions = [
                mapping.position_from(&current.id, from_positions[0]),
                mapping.position_from(&current.id, from_positions[1]),
            ];
            let to_positions = [
                to_positions[0]
                    .clone()
                    .map_err(|detail| binary_map_route_error(connection, detail))?,
                to_positions[1]
                    .clone()
                    .map_err(|detail| binary_map_route_error(connection, detail))?,
            ];
            current_lane_ordinal = mapped;
            Some(BinaryCableTraversal {
                from_lane: from_lane_ordinal,
                to_lane: mapped,
                from_positions,
                to_positions,
            })
        } else {
            None
        };
        if lane_mode {
            require_active_pair(index, current, from_lane_ordinal, connection)?;
            require_active_pair(index, peer, current_lane_ordinal, connection)?;
        }

        first_strands.get_or_insert(*strands);
        let current_medium = current.medium.ok_or_else(|| {
            route_error(
                connection,
                Some(&current.id),
                panel_id(&current.id),
                Some(current_lane_ordinal),
                PhysicalRouteFailure::MissingCableMedium,
            )
        })?;
        let route_medium = *first_medium.get_or_insert(current_medium);
        for connector in [current, peer] {
            let connector_medium = connector.medium.ok_or_else(|| {
                route_error(
                    connection,
                    Some(&connector.id),
                    panel_id(&connector.id),
                    Some(current_lane_ordinal),
                    PhysicalRouteFailure::MissingCableMedium,
                )
            })?;
            if connector_medium != route_medium {
                return Err(route_error(
                    connection,
                    Some(&connector.id),
                    panel_id(&connector.id),
                    Some(current_lane_ordinal),
                    PhysicalRouteFailure::MediumMismatch {
                        actual: connector_medium,
                        expected: route_medium,
                    },
                ));
            }
        }
        let role =
            cable_role(current_index, current, peer_index, peer, panels).ok_or_else(|| {
                route_error(
                    connection,
                    Some(current_id),
                    panel_id(current_id),
                    Some(current_lane_ordinal),
                    PhysicalRouteFailure::UnboundTermination,
                )
            })?;
        let length = exact_authored_pair_length(current, peer).map_err(|error| {
            route_error(
                connection,
                Some(current_id),
                panel_id(current_id),
                Some(current_lane_ordinal),
                PhysicalRouteFailure::InvalidCableLength {
                    detail: error.to_string(),
                },
            )
        })?;
        scratch.steps.push(TracedStep::Cable {
            connector_a: current_index,
            connector_b: peer_index,
            cable_ordinal,
            role,
            strand_count: *strands,
            position_map,
            length,
            medium: route_medium,
            lane_a: from_lane_ordinal,
            lane_b: current_lane_ordinal,
            lane_mode,
        });

        if peer.bind_port.is_some() && !panels.is_face(peer_index) {
            let end_port = index
                .logical_port_for_connector(peer_index, current_lane_ordinal, fabric)
                .ok_or_else(|| {
                    route_error(
                        connection,
                        Some(&peer.id),
                        panel_id(&peer.id),
                        Some(current_lane_ordinal),
                        PhysicalRouteFailure::MissingLogicalEndpoint,
                    )
                })?;
            if let Some(expected) = expected_end_port {
                if end_port != expected {
                    return Err(route_error(
                        connection,
                        Some(&peer.id),
                        panel_id(&peer.id),
                        Some(current_lane_ordinal),
                        PhysicalRouteFailure::UnexpectedEndpoint {
                            actual: end_port.to_string(),
                            expected: expected.to_string(),
                        },
                    ));
                }
            }
            let route_strands = if lane_mode {
                match (first_medium, first_strands) {
                    // Copper lanes split the whole connector evenly, a pair and its ground
                    // (RT-ARCH-1004; the rule of `verilog_lanes::cable_lane_positions`).
                    (Some(fabric_model::CableMedium::Copper), Some(whole))
                        if start_lane_count > 1 =>
                    {
                        u16::try_from(start_lane_count)
                            .ok()
                            .and_then(|lanes| whole.checked_div(lanes))
                            .unwrap_or(fabric_model::connector_geometry::ACTIVE_PAIR_POSITIONS)
                    }
                    // `ActiveTxRxPair` proves two distinct occupied positions.
                    // Unused shell positions are not assigned to any logical lane.
                    _ => fabric_model::connector_geometry::ACTIVE_PAIR_POSITIONS,
                }
            } else {
                first_strands.expect("a completed route has a first cable")
            };
            return Ok(TracedEnds {
                start_port,
                end_port,
                strands: route_strands,
                medium: first_medium.expect("a completed route has a first cable"),
            });
        }

        let Some(&face) = panels.faces.get(&peer_index) else {
            return Err(route_error(
                connection,
                Some(&peer.id),
                None,
                Some(current_lane_ordinal),
                PhysicalRouteFailure::UnboundTermination,
            ));
        };
        let (crossed_index, crossed_id, crossed_lane_ordinal, crossing) = panel_cross_indexed(
            face,
            &peer.id,
            current_lane_ordinal,
            panels,
            index,
            connection,
        )?;
        let crossed_connector = &fabric.connectors[crossed_index];
        let crossed: &ConnectorId = crossed_id.as_ref().unwrap_or(&crossed_connector.id);
        let panel = crossing.panel.id.as_str();
        if lane_mode {
            require_active_pair(index, crossed_connector, crossed_lane_ordinal, connection)?;
        }
        let crossed_medium = crossed_connector.medium.ok_or_else(|| {
            route_error(
                connection,
                Some(crossed),
                Some(panel),
                Some(crossed_lane_ordinal),
                PhysicalRouteFailure::MissingCableMedium,
            )
        })?;
        if crossed_medium != route_medium {
            return Err(route_error(
                connection,
                Some(crossed),
                Some(panel),
                Some(crossed_lane_ordinal),
                PhysicalRouteFailure::MediumMismatch {
                    actual: crossed_medium,
                    expected: route_medium,
                },
            ));
        }
        let source_face = panel_cross_traced_face(
            &crossing,
            crossing.source_side,
            crossing.source_position,
            peer_index,
            peer,
            current_lane_ordinal,
            index,
            connection,
        )?;
        let target_face = panel_cross_traced_face(
            &crossing,
            crossing.source_side.opposite(),
            crossing.target_position,
            crossed_index,
            crossed_connector,
            crossed_lane_ordinal,
            index,
            connection,
        )?;
        let (front, back) = match crossing.source_side {
            PanelSide::Front => (source_face, target_face),
            PanelSide::Back => (target_face, source_face),
        };
        scratch.steps.push(TracedStep::PanelCross {
            panel: crossing.panel,
            connector_a: peer_index,
            connector_b: crossed_index,
            connector_b_id: crossed_id.clone(),
            lane_ordinal: current_lane_ordinal,
            mapped_lane_ordinal: crossed_lane_ordinal,
            front,
            back,
            medium: route_medium,
        });
        current_label = match crossed_id {
            Some(id) => std::borrow::Cow::Owned(id),
            None => std::borrow::Cow::Borrowed(&crossed_connector.id),
        };
        current_index = crossed_index;
        current_lane_ordinal = crossed_lane_ordinal;
    }
}

/// Trace a connector/lane to an owned diagnostic route.
#[allow(clippy::too_many_arguments)]
fn trace_from_connector(
    fabric: &FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'_>,
    start_connector_id: &ConnectorId,
    start_lane_ordinal: u32,
    start_lane_count: u32,
    connection: Option<&RouteContext<'_>>,
    expected_end_port: Option<&str>,
) -> Result<PhysicalRoute, PhysicalRouteError> {
    let mut scratch = RouteScratch::default();
    let ends = trace_into(
        fabric,
        index,
        panels,
        &mut scratch,
        start_connector_id,
        None,
        start_lane_ordinal,
        start_lane_count,
        connection,
        expected_end_port,
    )?;
    Ok(TracedRoute::new(fabric, ends, &scratch.steps).to_owned_route())
}

/// RT-ARCH-105 schema 2: trace the binary remainder of a multi-segment leg
/// from its single assembly hand-over at a panel face port to the leg's other
/// endpoint. The remainder must be exactly the leg's other declared segments,
/// carry its medium and two-strand pair, and the assembly length plus the
/// remainder's exact cable lengths must equal the leg length.
fn trace_assembly_hop_remainder<'fabric>(
    fabric: &'fabric FabricDef,
    index: &ConnectorIndex,
    panels: &PanelLookupIndex<'fabric>,
    scratch: &mut RouteScratch<'fabric>,
    connection: &ConnectionDef,
    hops: &[AssemblyHop],
    authored_ids: &HashMap<&str, &str>,
) -> Result<TracedEnds<'fabric>, PhysicalRouteError> {
    let context = RouteContext {
        source_port: &connection.src_path,
        target_port: &connection.dst_path,
    };
    let [hop] = hops else {
        return Err(authored_membership_error(
            Some(connection),
            "a leg through more than one cable assembly hand-over is unsupported".into(),
        ));
    };
    let hand_over = ConnectorId::Opaque(hop.panel_face.clone().into_boxed_str());
    let face = panels
        .port_faces
        .get(hop.panel_face.as_str())
        .ok_or_else(|| {
            route_error(
                Some(&context),
                Some(&hand_over),
                None,
                Some(0),
                PhysicalRouteFailure::UnboundTermination,
            )
        })?;
    let (crossed_index, crossed_id, crossed_lane_ordinal, _) = panel_cross_indexed(
        *face,
        &hand_over,
        hop.panel_lane,
        panels,
        index,
        Some(&context),
    )?;
    let crossed = crossed_id
        .as_ref()
        .unwrap_or(&fabric.connectors[crossed_index].id);
    // The remainder starts on the connector the panel face crosses to. When the index holds no
    // lane evidence for it, the handover face declares its lanes (RT-ARCH-1004) if that connector
    // is one whole face of as many lanes (a trunk lane cable); a connector of fewer lanes is one
    // of the single-lane cables the face breaks out into.
    let declared_lanes = (index
        .connector_profile(&fabric.connectors[crossed_index].connector_type)
        .map(|profile| profile.active_pairs.len())
        == usize::try_from(hop.panel_lanes).ok())
    .then_some(hop.panel_lanes);
    let lane_count = index
        .lane_count_for_connector(crossed_index, fabric)
        .map_or(Ok(declared_lanes.unwrap_or(1)), u32::try_from)
        .map_err(|_| {
            authored_membership_error(Some(connection), "lane count exceeds u32".into())
        })?;
    let far_end = if hop.segment_index == 0 {
        connection.dst_path.as_str()
    } else {
        connection.src_path.as_str()
    };
    let ends = trace_into_with(
        fabric,
        index,
        panels,
        scratch,
        crossed,
        Some(crossed_index),
        crossed_lane_ordinal,
        lane_count,
        declared_lanes,
        Some(&context),
        Some(far_end),
    )?;
    let route = TracedRoute::new(fabric, ends, &scratch.steps);
    validate_authored_route_membership(connection, Some(hop.segment_index), &route, authored_ids)?;
    // RT-ARCH-968: the remainder carries the strands of the leg (the lane positions of the
    // branch connector the assembly lands on), not a constant two.
    if route.medium != connection.medium || route.strands != connection.positions {
        return Err(authored_membership_error(
            Some(connection),
            format!(
                "binary remainder after cable assembly {} changes medium or two-strand pair",
                hop.assembly
            ),
        ));
    }
    let mut length = Some(hop.length);
    for step in route.steps {
        if let TracedStep::Cable { length: cable, .. } = step {
            length = match (length, cable) {
                (Some(total), Some(cable)) => total.checked_add(*cable),
                _ => None,
            };
        }
    }
    if length != connection.length_nm {
        return Err(authored_membership_error(
            Some(connection),
            format!(
                "leg length {} is not cable assembly {} ({}) plus its exact binary remainder",
                connection
                    .length_nm
                    .map_or_else(|| "unknown".to_string(), |length| length.to_string()),
                hop.assembly,
                hop.length
            ),
        ));
    }
    Ok(ends)
}

#[cfg(test)]
fn panel_cross_for_lane<'a>(
    connector_id: &ConnectorId,
    lane_ordinal: u32,
    panels: &PanelLookupIndex<'a>,
    index: &ConnectorIndex,
    connection: Option<&RouteContext<'_>>,
) -> Result<(ConnectorId, u32, PanelCrossing<'a>), PhysicalRouteError> {
    let face = index
        .by_id
        .get(connector_id.to_string().as_str())
        .and_then(|connector_index| panels.faces.get(connector_index));
    let Some(&face) = face else {
        return Err(route_error(
            connection,
            Some(connector_id),
            None,
            Some(lane_ordinal),
            PhysicalRouteFailure::UnboundTermination,
        ));
    };
    let (crossed_index, crossed_id, crossed_lane_ordinal, crossing) =
        panel_cross_indexed(face, connector_id, lane_ordinal, panels, index, connection)?;
    let crossed = crossed_id.unwrap_or_else(|| panels.connectors[crossed_index].id.clone());
    Ok((crossed, crossed_lane_ordinal, crossing))
}

/// Cross one panel from an exact face. `connector_id` names the arriving
/// connector, or the authored face port of an RT-ARCH-105 schema 2 assembly
/// hand-over, in diagnostics only.
///
/// Returns the crossed connector's ordinal, its synthesized identity when the
/// opposite face was resolved by rendered identity rather than by its
/// occupant, the mapped lane, and the crossing (RT-ARCH-079: the face lookup
/// allocates nothing).
#[allow(clippy::type_complexity)]
fn panel_cross_indexed<'a>(
    face: FaceKey<'a>,
    connector_id: &ConnectorId,
    lane_ordinal: u32,
    panels: &PanelLookupIndex<'a>,
    index: &ConnectorIndex,
    connection: Option<&RouteContext<'_>>,
) -> Result<(usize, Option<ConnectorId>, u32, PanelCrossing<'a>), PhysicalRouteError> {
    let panel = panels.get(face.panel_path).ok_or_else(|| {
        route_error(
            connection,
            Some(connector_id),
            Some(face.panel_path),
            Some(lane_ordinal),
            PhysicalRouteFailure::MissingPanel,
        )
    })?;
    let wiring = panel.wiring.as_ref().ok_or_else(|| {
        route_error(
            connection,
            Some(connector_id),
            Some(&panel.id),
            Some(lane_ordinal),
            PhysicalRouteFailure::MissingPanelWiring,
        )
    })?;
    let back_positions = panel.back_positions.unwrap_or(panel.positions);
    // An ordered schedule (RT-ARCH-107) is a per-position breakout.
    let is_breakout = matches!(
        wiring,
        WiringPattern::Structured(
            WiringPatternStructured::Breakout { .. } | WiringPatternStructured::Schedule { .. }
        )
    );

    let invalid_mapping = |detail: String| {
        route_error(
            connection,
            Some(connector_id),
            Some(&panel.id),
            Some(lane_ordinal),
            PhysicalRouteFailure::InvalidLaneMapping { detail },
        )
    };
    let map_error = |error: fabric_model::tier_error::TierError| invalid_mapping(error.to_string());
    let breakout_active_pair_counts =
        |front_position: u32, candidate_count: usize| -> Result<(u32, u32), PhysicalRouteError> {
            let scheduled = wiring
                .schedule()
                .and_then(|segments| segments.get(usize::try_from(front_position).ok()?));
            let front_connector_type = match scheduled {
                Some(segment) => segment.front_connector.as_str(),
                None => panel
                    .front_connector
                    .as_deref()
                    .unwrap_or(panel.connector_type.as_str()),
            };
            let back_connector_type = match scheduled {
                Some(segment) => Some(segment.back_connector.as_str()),
                None => panel.back_connector.as_deref(),
            };
            let Some(back_connector_type) = back_connector_type else {
                return Err(invalid_mapping(
                    "breakout panel is missing its explicit back connector type; author \
                     back_connector or rematerialize with a CompuTwin version that preserves \
                     panel face declarations"
                        .to_string(),
                ));
            };
            let active_pair_count = |connector_type: &str| -> Result<u32, PhysicalRouteError> {
                let profile = index.connector_profile(connector_type).ok_or_else(|| {
                    route_error(
                        connection,
                        Some(connector_id),
                        Some(&panel.id),
                        Some(lane_ordinal),
                        PhysicalRouteFailure::MissingActivePairProfile {
                            connector_type: connector_type.to_string(),
                        },
                    )
                })?;
                u32::try_from(profile.active_pairs.len()).map_err(|_| {
                    invalid_mapping(format!(
                        "connector type '{connector_type}' active-pair count exceeds u32"
                    ))
                })
            };
            let front_active_pairs = active_pair_count(front_connector_type)?;
            let back_active_pairs = active_pair_count(back_connector_type)?;
            if front_active_pairs == 0 || back_active_pairs == 0 {
                return Err(invalid_mapping(format!(
                    "breakout requires positive active-pair capacity, but front type \
                     '{front_connector_type}' has {front_active_pairs} and back type \
                     '{back_connector_type}' has {back_active_pairs}"
                )));
            }
            let candidate_count = u32::try_from(candidate_count)
                .map_err(|_| invalid_mapping("breakout candidate count exceeds u32".to_string()))?;
            let back_group_active_pairs = back_active_pairs
                .checked_mul(candidate_count)
                .ok_or_else(|| {
                    invalid_mapping("breakout active-pair capacity overflows u32".to_string())
                })?;
            if front_active_pairs != back_group_active_pairs {
                return Err(invalid_mapping(format!(
                    "front type '{front_connector_type}' exposes {front_active_pairs} active \
                     pairs, but {candidate_count} back connector(s) of type \
                     '{back_connector_type}' expose {back_group_active_pairs}; breakout \
                     active-pair capacity must be conserved"
                )));
            }
            Ok((front_active_pairs, back_active_pairs))
        };
    // `PanelLookupIndex::build` validated this wiring for these exact
    // position counts, so the allocation-free mappings apply.
    let (target_position, target_lane_ordinal) = match face.side {
        // A lane shuffle sends each lane to its own (position, lane) (RT-ARCH-814 step 4b.3c-vocab).
        PanelSide::Front
            if matches!(
                wiring,
                WiringPattern::Structured(WiringPatternStructured::LaneShuffle { .. })
            ) =>
        {
            wiring
                .lane_front_to_back(face.position, lane_ordinal)
                .ok_or_else(|| {
                    invalid_mapping(format!(
                        "lane shuffle front position {} has no lane {lane_ordinal}",
                        face.position
                    ))
                })?
        }
        PanelSide::Back
            if matches!(
                wiring,
                WiringPattern::Structured(WiringPatternStructured::LaneShuffle { .. })
            ) =>
        {
            wiring
                .lane_back_to_front(face.position, lane_ordinal)
                .ok_or_else(|| {
                    invalid_mapping(format!(
                        "lane shuffle back position {} has no lane {lane_ordinal}",
                        face.position
                    ))
                })?
        }
        PanelSide::Front => {
            let candidates = wiring
                .front_to_back_range_prevalidated(face.position, panel.positions)
                .map_err(map_error)?;
            if is_breakout {
                let (front_active_pairs, back_active_pairs) =
                    breakout_active_pair_counts(face.position, candidates.len())?;
                if lane_ordinal >= front_active_pairs {
                    return Err(invalid_mapping(format!(
                        "breakout front position {} exposes {front_active_pairs} active-pair lanes",
                        face.position
                    )));
                }
                let candidate_ordinal = lane_ordinal / back_active_pairs;
                let Some(candidate) = candidates.clone().nth(candidate_ordinal as usize) else {
                    return Err(invalid_mapping(format!(
                        "breakout lane {lane_ordinal} selects absent candidate ordinal \
                         {candidate_ordinal}"
                    )));
                };
                (candidate, lane_ordinal % back_active_pairs)
            } else {
                if candidates.len() != 1 {
                    return Err(invalid_mapping(format!(
                        "non-breakout front position {} maps to {} back positions",
                        face.position,
                        candidates.len()
                    )));
                }
                (candidates.start, lane_ordinal)
            }
        }
        PanelSide::Back => {
            let front_position = wiring
                .back_to_front_prevalidated(face.position, panel.positions, back_positions)
                .map_err(map_error)?;
            if is_breakout {
                let candidates = wiring
                    .front_to_back_range_prevalidated(front_position, panel.positions)
                    .map_err(map_error)?;
                let (_front_active_pairs, back_active_pairs) =
                    breakout_active_pair_counts(front_position, candidates.len())?;
                if lane_ordinal >= back_active_pairs {
                    return Err(invalid_mapping(format!(
                        "breakout back position {} exposes {back_active_pairs} active-pair lanes",
                        face.position
                    )));
                }
                // The candidates are one contiguous ascending range.
                let Some(ordinal) = candidates
                    .contains(&face.position)
                    .then(|| (face.position - candidates.start) as usize)
                else {
                    return Err(invalid_mapping(format!(
                        "back position {} is absent from its breakout group",
                        face.position
                    )));
                };
                let ordinal = u32::try_from(ordinal).map_err(|_| {
                    invalid_mapping("breakout candidate ordinal exceeds u32".to_string())
                })?;
                let front_lane_offset =
                    ordinal.checked_mul(back_active_pairs).ok_or_else(|| {
                        invalid_mapping(
                            "breakout active-pair lane offset overflows u32".to_string(),
                        )
                    })?;
                let front_lane = front_lane_offset.checked_add(lane_ordinal).ok_or_else(|| {
                    invalid_mapping("breakout active-pair lane ordinal overflows u32".to_string())
                })?;
                (front_position, front_lane)
            } else {
                (front_position, lane_ordinal)
            }
        }
    };

    let target_face = FaceKey {
        panel_path: face.panel_path,
        position: target_position,
        side: face.side.opposite(),
    };
    let crossing = PanelCrossing {
        panel,
        source_side: face.side,
        source_position: face.position,
        target_position,
    };
    if let Some(&target_index) = panels.connectors_by_face.get(&target_face) {
        return Ok((target_index, None, target_lane_ordinal, crossing));
    }
    let ports = match target_face.side {
        PanelSide::Front => &panel.front_ports,
        PanelSide::Back => &panel.back_ports,
    };
    let target = ports
        .as_ref()
        .and_then(|ports| ports.get(target_position as usize))
        .map(|port| ConnectorId::Opaque(port.clone().into_boxed_str()))
        .unwrap_or_else(|| {
            ConnectorId::panel_face_at(face.panel_path, target_position, face.side.opposite())
        });
    let Some(&target_index) = index.by_id.get(target.to_string().as_str()) else {
        return Err(route_error(
            connection,
            Some(connector_id),
            Some(&panel.id),
            Some(lane_ordinal),
            PhysicalRouteFailure::MissingOppositeFace {
                expected_connector_id: target,
            },
        ));
    };
    Ok((target_index, Some(target), target_lane_ordinal, crossing))
}

/// Exact panel and face positions selected by one lane crossing.
#[derive(Debug)]
struct PanelCrossing<'a> {
    panel: &'a PatchPanelDef,
    source_side: PanelSide,
    source_position: u32,
    target_position: u32,
}

/// Build one side-labeled crossing face from the exact connector on that
/// face. The connector's profile must agree with the panel's effective
/// declaration for that side; a contradiction or missing profile fails
/// closed instead of copying the other side's metadata.
#[allow(clippy::too_many_arguments)]
fn panel_cross_traced_face(
    crossing: &PanelCrossing<'_>,
    side: PanelSide,
    position: u32,
    connector_index: usize,
    connector: &ConnectorDef,
    lane_ordinal: u32,
    index: &ConnectorIndex,
    connection: Option<&RouteContext<'_>>,
) -> Result<TracedFace, PhysicalRouteError> {
    let panel = crossing.panel;
    // Ordered schedules declare one profile per position (RT-ARCH-107).
    let (declared, position_capacity) = match side {
        PanelSide::Front => (
            panel
                .front_connector_type_at(position)
                .unwrap_or(panel.effective_front_connector_type()),
            panel.positions,
        ),
        PanelSide::Back => (
            panel
                .back_connector_type_at(position)
                .unwrap_or(panel.effective_back_connector_type()),
            panel.effective_back_positions(),
        ),
    };
    let fail = |reason| {
        route_error(
            connection,
            Some(&connector.id),
            Some(&panel.id),
            Some(lane_ordinal),
            reason,
        )
    };
    if connector.connector_type != declared {
        return Err(fail(PhysicalRouteFailure::PanelCrossProfileMismatch {
            side: side_name(side).to_string(),
            connector_type: connector.connector_type.clone(),
            declared: declared.to_string(),
        }));
    }
    if position >= position_capacity {
        return Err(fail(PhysicalRouteFailure::InvalidLaneMapping {
            detail: format!(
                "{} position {position} is outside the declared {position_capacity}-position face",
                side_name(side)
            ),
        }));
    }
    let profile = index
        .connector_profile(&connector.connector_type)
        .ok_or_else(|| {
            fail(PhysicalRouteFailure::MissingActivePairProfile {
                connector_type: connector.connector_type.clone(),
            })
        })?;
    let active_pairs = u32::try_from(profile.active_pairs.len())
        .expect("connector active-pair population fits u32");
    Ok(TracedFace {
        connector: connector_index,
        position,
        position_capacity,
        active_pairs,
        lane_ordinal,
    })
}

/// Owned form of [`panel_cross_traced_face`] for diagnostics and tests.
#[cfg(test)]
fn panel_cross_face(
    crossing: &PanelCrossing<'_>,
    side: PanelSide,
    position: u32,
    connector: &ConnectorDef,
    lane_ordinal: u32,
    index: &ConnectorIndex,
    connection: Option<&RouteContext<'_>>,
) -> Result<PanelCrossFace, PhysicalRouteError> {
    let face = panel_cross_traced_face(
        crossing,
        side,
        position,
        usize::MAX,
        connector,
        lane_ordinal,
        index,
        connection,
    )?;
    Ok(PanelCrossFace {
        connector: connector.id.clone(),
        position: face.position,
        connector_type: connector.connector_type.clone(),
        position_capacity: face.position_capacity,
        active_pairs: face.active_pairs,
        lane_ordinal: face.lane_ordinal,
    })
}

fn side_name(side: PanelSide) -> &'static str {
    match side {
        PanelSide::Front => "front",
        PanelSide::Back => "back",
    }
}

fn find_start_connector(
    connection: &ConnectionDef,
    index: &ConnectorIndex,
) -> Option<ConnectorPortRef> {
    index.port_ref(connection.src_path.as_str())
}

fn assign_authored_patch_roles(
    steps: &mut [TracedStep<'_>],
    ends: &TracedEnds<'_>,
    connection: &ConnectionDef,
) {
    let forward = ends.start_port == Some(connection.src_path.as_str())
        && ends.end_port == connection.dst_path;
    let reverse = ends.start_port == Some(connection.dst_path.as_str())
        && ends.end_port == connection.src_path;
    if !forward && !reverse {
        return;
    }

    let is_patch = |step: &TracedStep<'_>| {
        matches!(
            step,
            TracedStep::Cable {
                role: PhysicalCableRole::Patch,
                ..
            }
        )
    };
    let (Some(first), Some(last)) = (
        steps.iter().position(is_patch),
        steps.iter().rposition(is_patch),
    ) else {
        return;
    };
    if first == last {
        return;
    }

    let (first_role, last_role) = if forward {
        (PhysicalCableRole::PatchSrc, PhysicalCableRole::PatchDst)
    } else {
        (PhysicalCableRole::PatchDst, PhysicalCableRole::PatchSrc)
    };
    if let TracedStep::Cable { role, .. } = &mut steps[first] {
        *role = first_role;
    }
    if let TracedStep::Cable { role, .. } = &mut steps[last] {
        *role = last_role;
    }
}

fn cable_role(
    current_index: usize,
    current: &ConnectorDef,
    peer_index: usize,
    peer: &ConnectorDef,
    panels: &PanelLookupIndex<'_>,
) -> Option<PhysicalCableRole> {
    let current_panel = panels.is_face(current_index);
    let peer_panel = panels.is_face(peer_index);
    match (
        current.bind_port.is_some() && !current_panel,
        current_panel,
        peer.bind_port.is_some() && !peer_panel,
        peer_panel,
    ) {
        (true, false, true, false) => Some(PhysicalCableRole::Direct),
        (true, false, false, true) => Some(PhysicalCableRole::Patch),
        (false, true, false, true) => Some(PhysicalCableRole::Trunk),
        (false, true, true, false) => Some(PhysicalCableRole::Patch),
        _ => None,
    }
}

fn panel_id(connector_id: &ConnectorId) -> Option<&str> {
    match connector_id {
        ConnectorId::PanelFace(face) => Some(face.panel_path.as_str()),
        ConnectorId::Direct(_) | ConnectorId::Opaque(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::schema::{NodeKind, WiringPatternName};
    use fabric_model::{
        ComputeDef, PatchPanelDef, PortDef, PortDirection, SwitchDef, TransceiverDef,
    };

    fn connector_with_type(
        id: ConnectorId,
        connector_type: &str,
        bind_port: Option<&str>,
        mate_key: Option<&str>,
    ) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id,
            connector_type: connector_type.to_string(),
            bind_port: bind_port.map(str::to_string),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: mate_key.map(str::to_string),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        }
    }

    fn connector(id: ConnectorId, bind_port: Option<&str>, mate_key: Option<&str>) -> ConnectorDef {
        connector_with_type(id, "Mpo8", bind_port, mate_key)
    }

    fn panel_with_connector_types(
        id: &str,
        positions: u32,
        back_positions: u32,
        wiring: Option<WiringPattern>,
        front_connector: &str,
        back_connector: &str,
    ) -> PatchPanelDef {
        PatchPanelDef {
            front_ports: None,
            back_ports: None,
            geometry: None,
            row_layout: None,
            id: id.to_string(),
            rack_id: "rack".to_string(),
            positions,
            connector_type: front_connector.to_string(),
            panel_type: "typed-test-panel".to_string(),
            label: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            part: None,
            modules: Vec::new(),
            accessories: Vec::new(),
            template: None,
            wiring,
            front_connector: Some(front_connector.to_string()),
            back_connector: Some(back_connector.to_string()),
            back_positions: Some(back_positions),
        }
    }

    fn panel(
        id: &str,
        positions: u32,
        back_positions: u32,
        wiring: Option<WiringPattern>,
    ) -> PatchPanelDef {
        panel_with_connector_types(id, positions, back_positions, wiring, "Mpo8", "Mpo8")
    }

    fn breakout_panel_faces(front_connector: &str, back_connector: &str) -> FabricDef {
        let panel_id = "rack.breakout";
        let mut fabric = FabricDef::default();
        fabric.panels.push(panel_with_connector_types(
            panel_id,
            1,
            2,
            Some(WiringPattern::Structured(
                WiringPatternStructured::Breakout {
                    ratio: "1:2".to_string(),
                },
            )),
            front_connector,
            back_connector,
        ));
        fabric.connectors.push(connector_with_type(
            ConnectorId::panel_face_at(panel_id, 0, PanelSide::Front),
            front_connector,
            None,
            None,
        ));
        for position in 0..2 {
            fabric.connectors.push(connector_with_type(
                ConnectorId::panel_face_at(panel_id, position, PanelSide::Back),
                back_connector,
                None,
                None,
            ));
        }
        fabric
    }

    fn direct_fabric() -> FabricDef {
        let source = "rack.source.p0";
        let target = "rack.target.p0";
        let mate_key = "direct-cable";
        let mut fabric = FabricDef::default();
        fabric.connectors = vec![
            connector(
                ConnectorId::direct_for_pair(source, target),
                Some(source),
                Some(mate_key),
            ),
            connector(
                ConnectorId::direct_for_pair(target, source),
                Some(target),
                Some(mate_key),
            ),
        ];
        fabric.connections.push(ConnectionDef {
            src_path: source.to_string(),
            dst_path: target.to_string(),
            positions: 8,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some(mate_key.to_string()),
            polarity: None,
        });
        fabric
    }

    /// Two devices joined by one lane-grouped cable of `connector_type`
    /// with `lanes` logical lanes, each declaring the catalog per-lane
    /// strand count.
    fn lane_mode_fabric(connector_type: &str, lanes: u32) -> FabricDef {
        let lane_strands = fabric_model::breakout::default_connector_catalog()[connector_type]
            .lane_positions(lanes as usize)
            .unwrap();
        let source_device = "rack.source";
        let target_device = "rack.target";
        let source_ports = (0..lanes)
            .map(|lane| PortDef {
                index: lane,
                path: format!("{source_device}.p{lane}"),
                direction: PortDirection::Fabric,
            })
            .collect::<Vec<_>>();
        let target_ports = (0..lanes)
            .map(|lane| PortDef {
                index: lane,
                path: format!("{target_device}.p{lane}"),
                direction: PortDirection::Fabric,
            })
            .collect::<Vec<_>>();
        let source_paths = source_ports
            .iter()
            .map(|port| port.path.clone())
            .collect::<Vec<_>>();
        let target_paths = target_ports
            .iter()
            .map(|port| port.path.clone())
            .collect::<Vec<_>>();
        let transceiver = |id: &str, device: &str, lanes: Vec<String>| TransceiverDef {
            id: id.into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: lanes[0].clone(),
            connector_ids: vec![lanes[0].clone()],
            connector_types: vec![connector_type.into()],
            connector_lane_ports: vec![lanes],
            device_path: Some(device.into()),
            port_index: Some(0),
            port_label: Some("1".into()),
            part: None,
        };

        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "source".into(),
            path: source_device.into(),
            tier: "leaf".into(),
            num_ports: lanes,
            ports: source_ports,
            ..SwitchDef::default()
        });
        fabric.computes.push(ComputeDef {
            name: "target".into(),
            path: target_device.into(),
            num_nics: lanes,
            ports: target_ports,
            ..ComputeDef::default()
        });
        fabric.transceivers = vec![
            transceiver("rack.source.xcvr0", source_device, source_paths.clone()),
            transceiver("rack.target.xcvr0", target_device, target_paths.clone()),
        ];
        let mate_key = "mpo12-lane-cable";
        fabric.connectors = vec![
            ConnectorDef {
                authored_cable_id: None,
                id: ConnectorId::direct_for_pair(&source_paths[0], &target_paths[0]),
                connector_type: connector_type.into(),
                bind_port: Some(source_paths[0].clone()),
                parent: Some("rack.source.xcvr0".into()),
                parent_index: Some(0),
                position: None,
                mate_key: Some(mate_key.into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(1.0),
                part: None,
                medium: Some(CableMedium::Fiber),
            },
            ConnectorDef {
                authored_cable_id: None,
                id: ConnectorId::direct_for_pair(&target_paths[0], &source_paths[0]),
                connector_type: connector_type.into(),
                bind_port: Some(target_paths[0].clone()),
                parent: Some("rack.target.xcvr0".into()),
                parent_index: Some(0),
                position: None,
                mate_key: Some(mate_key.into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(1.0),
                part: None,
                medium: Some(CableMedium::Fiber),
            },
        ];
        fabric.connections = source_paths
            .into_iter()
            .zip(target_paths)
            .map(|(source, target)| ConnectionDef {
                src_path: source,
                dst_path: target,
                positions: lane_strands,
                length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
                length_unknown: None,
                cable_name: None,
                segment_cable_ids: Vec::new(),
                bundle_name: None,
                medium: CableMedium::Fiber,
                mate_key: Some(mate_key.into()),
                polarity: None,
            })
            .collect();
        fabric
    }

    fn nvlink_fabric() -> FabricDef {
        let source = "rack.compute.gpu0.nvlink_p0";
        let target = "rack.switch.p0";
        let mate_key = "authored opaque nvlink cable key";
        let mut fabric = FabricDef::default();
        fabric.computes.push(ComputeDef {
            name: "gpu0".to_string(),
            path: "rack.compute.gpu0".to_string(),
            num_nics: 0,
            num_nvlink_ports: 1,
            nvlink_ports: vec![PortDef {
                index: 0,
                path: source.to_string(),
                direction: PortDirection::Fabric,
            }],
            height_u: Some(1),
            ..ComputeDef::default()
        });
        fabric.switches.push(SwitchDef {
            name: "switch".to_string(),
            path: "rack.switch".to_string(),
            tier: "opaque auxiliary tier".to_string(),
            num_ports: 1,
            ports: vec![PortDef {
                index: 0,
                path: target.to_string(),
                direction: PortDirection::Fabric,
            }],
            height_u: Some(1),
            ..SwitchDef::default()
        });
        fabric
            .auxiliary_switch_kinds
            .insert("rack.switch".to_string(), NodeKind::NvSwitch);
        fabric.connectors = vec![
            ConnectorDef {
                authored_cable_id: None,
                id: ConnectorId::direct_for_pair(source, target),
                connector_type: "Simplex".to_string(),
                bind_port: Some(source.to_string()),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(mate_key.to_string()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(1.0),
                part: None,
                medium: Some(CableMedium::Copper),
            },
            ConnectorDef {
                authored_cable_id: None,
                id: ConnectorId::direct_for_pair(target, source),
                connector_type: "Simplex".to_string(),
                bind_port: Some(target.to_string()),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(mate_key.to_string()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(1.0),
                part: None,
                medium: Some(CableMedium::Copper),
            },
        ];
        fabric.connections.push(ConnectionDef {
            src_path: source.to_string(),
            dst_path: target.to_string(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Copper,
            mate_key: None,
            polarity: None,
        });
        fabric
    }

    fn materialized_nvlink_cable(fabric: &FabricDef) -> MvCable {
        let connector_a = &fabric.connectors[0];
        let connector_b = &fabric.connectors[1];
        MvCable {
            id: "materialized-nvlink-cable".to_string(),
            connector_a: connector_a.id.clone(),
            connector_b: connector_b.id.clone(),
            strand_count: 1,
            length_m: Some(1.0),
            length_unknown: None,
            bundle: None,
            mate_key: connector_a
                .mate_key
                .clone()
                .expect("NVLink fixture connectors have an exact mate key"),
            part: None,
            medium: CableMedium::Copper,
            cable_class: None,
            weight_kg_per_m: None,
            total_weight_kg: None,
            weight_source: None,
            polarity: None,
        }
    }

    fn replace_compute_with_typed_gpu(fabric: &mut FabricDef) {
        let source = fabric.connections[0].src_path.clone();
        fabric.computes.clear();
        fabric.switches.push(SwitchDef {
            name: "gpu".to_string(),
            path: "rack.gpu".to_string(),
            tier: "opaque auxiliary tier".to_string(),
            num_ports: 1,
            ports: vec![PortDef {
                index: 0,
                path: source,
                direction: PortDirection::Fabric,
            }],
            height_u: Some(1),
            ..SwitchDef::default()
        });
        fabric
            .auxiliary_switch_kinds
            .insert("rack.gpu".to_string(), NodeKind::Gpu);
    }

    /// `nvlink_fabric` with the NVSwitch replaced by a second compute whose
    /// NVLink port is the target: an NVLink bridge between two GPU-side ends.
    fn gpu_to_gpu_nvlink_fabric() -> FabricDef {
        let mut fabric = nvlink_fabric();
        let source = fabric.connections[0].src_path.clone();
        let target = "rack.compute.gpu1.nvlink_p0".to_string();
        fabric.switches.clear();
        fabric.auxiliary_switch_kinds.clear();
        fabric.computes.push(ComputeDef {
            name: "gpu1".to_string(),
            path: "rack.compute.gpu1".to_string(),
            num_nics: 0,
            num_nvlink_ports: 1,
            nvlink_ports: vec![PortDef {
                index: 0,
                path: target.clone(),
                direction: PortDirection::Fabric,
            }],
            height_u: Some(1),
            ..ComputeDef::default()
        });
        fabric.connections[0].dst_path = target.clone();
        fabric.connectors[0].id = ConnectorId::direct_for_pair(&source, &target);
        fabric.connectors[1].id = ConnectorId::direct_for_pair(&target, &source);
        fabric.connectors[1].bind_port = Some(target);
        fabric
    }

    /// The medium of the proven NVLink route and of its one cable step.
    fn nvlink_route_media(fabric: &FabricDef) -> Vec<(CableMedium, CableMedium, u16)> {
        let mut media = Vec::new();
        validate_physical_routes_with_summary_and_catalog(
            fabric,
            &fabric_model::breakout::default_connector_catalog(),
            |_, _, route, _| {
                for segment in route.to_owned_route().segments {
                    if let PhysicalRouteSegment::Cable {
                        medium,
                        strand_count,
                        ..
                    } = segment
                    {
                        media.push((route.medium, medium, strand_count));
                    }
                }
                Ok::<(), std::convert::Infallible>(())
            },
        )
        .unwrap_or_else(|error| match error {
            PhysicalRouteValidationError::Route(error) => panic!("{error}"),
            PhysicalRouteValidationError::Visitor(never) => match never {},
        });
        media
    }

    /// RT-ARCH-766 F4: two GPUs joined by an NVLink bridge are both GPU-side.
    #[test]
    fn accepts_gpu_to_gpu_nvlink_bridge() {
        validate_physical_routes(&gpu_to_gpu_nvlink_fabric())
            .expect("an NVLink bridge between two typed GPU-side ports refines");
    }

    /// RT-ARCH-766 F4: the cable's connector capacity, not a constant 1.
    #[test]
    fn accepts_nvlink_pair_whose_connector_capacity_matches_strands() {
        let mut fabric = nvlink_fabric();
        for connector in &mut fabric.connectors {
            connector.connector_type = "LcDuplex".to_string();
        }
        fabric.connections[0].positions = 2;
        validate_physical_routes(&fabric).expect("a duplex NVLink cable with two positions");
        assert_eq!(
            nvlink_route_media(&fabric),
            vec![(CableMedium::Copper, CableMedium::Copper, 2)]
        );
    }

    /// RT-ARCH-766 F4: the medium comes from the cable, not a constant.
    #[test]
    fn accepts_fiber_nvlink_pair_when_connection_and_connectors_agree() {
        let mut fabric = nvlink_fabric();
        fabric.connections[0].medium = CableMedium::Fiber;
        for connector in &mut fabric.connectors {
            connector.medium = Some(CableMedium::Fiber);
        }
        assert_eq!(
            nvlink_route_media(&fabric),
            vec![(CableMedium::Fiber, CableMedium::Fiber, 1)]
        );
    }

    #[test]
    fn materialized_nvlink_cable_uses_cable_strand_count_and_medium() {
        let mut fabric = nvlink_fabric();
        for connector in &mut fabric.connectors {
            connector.connector_type = "LcDuplex".to_string();
        }
        let mut cable = materialized_nvlink_cable(&fabric);
        cable.strand_count = 2;
        fabric.connections.clear();
        validate_materialized_physical_routes(&fabric, &[cable])
            .expect("a materialized duplex NVLink cable with two strands");
    }

    #[test]
    fn rejects_nvlink_pair_whose_connector_medium_differs_from_connection() {
        let mut fabric = nvlink_fabric();
        for connector in &mut fabric.connectors {
            connector.medium = Some(CableMedium::Fiber);
        }
        let error = validate_physical_routes(&fabric)
            .expect_err("fiber connectors cannot refine a copper NVLink connection");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("connector medium is Some(Fiber)"),
            "{error}"
        );
    }

    fn panel_route_fabric(
        wiring: WiringPattern,
        positions: u32,
        back_positions: u32,
        front_position: u32,
        back_position: u32,
    ) -> FabricDef {
        panel_route_fabric_with_connector_types(
            wiring,
            positions,
            back_positions,
            front_position,
            back_position,
            "Mpo8",
            "Mpo8",
        )
    }

    fn panel_route_fabric_with_connector_types(
        wiring: WiringPattern,
        positions: u32,
        back_positions: u32,
        front_position: u32,
        back_position: u32,
        front_connector_type: &str,
        back_connector_type: &str,
    ) -> FabricDef {
        let source = "rack.source.p0";
        let target = "rack.target.p0";
        let panel_id = "rack.panel";
        let front = ConnectorId::panel_face_at(panel_id, front_position, PanelSide::Front);
        let back = ConnectorId::panel_face_at(panel_id, back_position, PanelSide::Back);
        let mut fabric = FabricDef::default();
        fabric.panels.push(panel_with_connector_types(
            panel_id,
            positions,
            back_positions,
            Some(wiring),
            front_connector_type,
            back_connector_type,
        ));
        fabric.connectors = vec![
            connector_with_type(
                ConnectorId::direct_for_pair(source, &front.to_string()),
                front_connector_type,
                Some(source),
                Some("patch"),
            ),
            connector_with_type(front, front_connector_type, None, Some("patch")),
            connector_with_type(back.clone(), back_connector_type, None, Some("drop")),
            connector_with_type(
                ConnectorId::direct_for_pair(&back.to_string(), target),
                back_connector_type,
                Some(target),
                Some("drop"),
            ),
        ];
        fabric.connections.push(ConnectionDef {
            src_path: source.to_string(),
            dst_path: target.to_string(),
            positions: 8,
            length_nm: Some(fabric_model::Length::from_cm(200).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("patch".to_string()),
            polarity: None,
        });
        fabric
    }

    fn two_panel_route_fabric() -> FabricDef {
        let source = "rack.source.p0";
        let target = "rack.target.p0";
        let source_panel = "rack.source_panel";
        let target_panel = "rack.target_panel";
        let source_front = ConnectorId::panel_face_at(source_panel, 0, PanelSide::Front);
        let source_back = ConnectorId::panel_face_at(source_panel, 0, PanelSide::Back);
        let target_front = ConnectorId::panel_face_at(target_panel, 0, PanelSide::Front);
        let target_back = ConnectorId::panel_face_at(target_panel, 0, PanelSide::Back);
        let mut fabric = FabricDef::default();
        fabric.panels.push(panel(
            source_panel,
            1,
            1,
            Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
        ));
        fabric.panels.push(panel(
            target_panel,
            1,
            1,
            Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
        ));
        fabric.connectors = vec![
            connector(
                ConnectorId::direct_for_pair(source, &source_front.to_string()),
                Some(source),
                Some("patch-source"),
            ),
            connector(source_front, None, Some("patch-source")),
            connector(source_back, None, Some("trunk")),
            connector(target_back, None, Some("trunk")),
            connector(target_front.clone(), None, Some("patch-target")),
            connector(
                ConnectorId::direct_for_pair(&target_front.to_string(), target),
                Some(target),
                Some("patch-target"),
            ),
        ];
        fabric.connections.push(ConnectionDef {
            src_path: source.to_string(),
            dst_path: target.to_string(),
            positions: 8,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("patch-source".to_string()),
            polarity: None,
        });
        fabric
    }

    fn repeated_binary_map_fabric(count: usize, mapped: bool) -> FabricDef {
        use fabric_model::binary_cable_map::BinaryCablePositionMap;
        use fabric_model::cable_assembly::{AssemblyPosition, AssemblyStrand};
        let template = serde_json::to_string(&lane_mode_fabric("Mpo12", 4)).unwrap();
        let mut fabric = FabricDef::default();
        for ordinal in 0..count {
            let owner = format!("fixed_part_{ordinal}");
            let bytes = template
                .replace("rack.source", &format!("source_{ordinal}"))
                .replace("rack.target", &format!("target_{ordinal}"))
                .replace("mpo12-lane-cable", &owner)
                .replace("Mpo12", "Mpo8");
            let mut part: FabricDef = serde_json::from_str(&bytes).unwrap();
            for (end, connector) in part.connectors.iter_mut().enumerate() {
                connector.id = ConnectorId::Opaque(format!("{owner}/end{end}").into());
                connector.authored_cable_id = Some(owner.clone());
            }
            let permutation = if mapped { [1, 2, 0, 3] } else { [0, 1, 2, 3] };
            for (lane, connection) in part.connections.iter_mut().enumerate() {
                connection.dst_path = format!("target_{ordinal}.p{}", permutation[lane]);
                connection.segment_cable_ids = vec![owner.clone()];
            }
            if mapped {
                let a = part.connectors[0].id.clone();
                let b = part.connectors[1].id.clone();
                let destinations = [1, 2, 0, 3, 5, 6, 4, 7];
                fabric.binary_cable_position_maps.insert(
                    owner,
                    BinaryCablePositionMap {
                        schema_version: 1,
                        specification_id: "fixture.fixed-cycle".into(),
                        specification_revision: "1".into(),
                        connector_a: a.clone(),
                        connector_b: b.clone(),
                        strands: destinations
                            .into_iter()
                            .enumerate()
                            .map(|(position, destination)| AssemblyStrand {
                                a: AssemblyPosition {
                                    terminal: a.to_string(),
                                    position: position as u16,
                                },
                                b: AssemblyPosition {
                                    terminal: b.to_string(),
                                    position: destination,
                                },
                            })
                            .collect(),
                    },
                );
            }
            fabric.switches.extend(part.switches);
            fabric.computes.extend(part.computes);
            fabric.transceivers.extend(part.transceivers);
            fabric.connectors.extend(part.connectors);
            fabric.connections.extend(part.connections);
        }
        fabric
    }

    #[test]
    fn binary_map_correspondence_work_is_linear_in_reused_parts() {
        let mut observed = Vec::new();
        for count in [16, 32] {
            let fabric = repeated_binary_map_fabric(count, true);
            BINARY_MAP_RECORD_COMPARISONS.with(|work| work.set(0));
            let validation = validate_physical_routes_with_summary(&fabric).unwrap();
            assert_eq!(validation.non_nvlink_connections, count * 4);
            let work = BINARY_MAP_RECORD_COMPARISONS.with(|work| work.get());
            println!(
                "mapped_parts={count} routes={} record_comparisons={work}",
                count * 4
            );
            observed.push((count, work));
            let diagnostic = diagnose_physical_routes(std::sync::Arc::new(fabric)).unwrap();
            BINARY_MAP_RECORD_COMPARISONS.with(|work| work.set(0));
            for connection in 0..count * 4 {
                diagnose_physical_route_for_connection(&diagnostic, connection).unwrap();
            }
            let query_work = BINARY_MAP_RECORD_COMPARISONS.with(|work| work.get());
            println!(
                "diagnostic_parts={count} routes={} record_comparisons={query_work}",
                count * 4
            );
            observed.push((count, query_work));
        }
        let mut malformed = repeated_binary_map_fabric(16, true);
        malformed.connectors[0].authored_cable_id = Some("wrong-owner".into());
        assert!(validate_physical_routes_with_summary(&malformed).is_err());
        let control = repeated_binary_map_fabric(32, false);
        BINARY_MAP_RECORD_COMPARISONS.with(|work| work.set(0));
        validate_physical_routes_with_summary(&control).unwrap();
        assert_eq!(BINARY_MAP_RECORD_COMPARISONS.with(|work| work.get()), 0);
        for (count, work) in observed {
            assert!(work <= count * 8, "binary-map correspondence exceeded linear work: {count} parts, {work} exact record comparisons");
        }
    }

    #[cfg(feature = "verilog")]
    fn load_fabric(design: &std::path::Path) -> FabricDef {
        let archive = tempfile::tempdir().unwrap();
        match crate::model_store::physical::build_archive(
            design,
            archive.path(),
            Default::default(),
            false,
        ) {
            Ok(_) => {
                let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
                crate::model_store::physical::load_primary(&db)
                    .unwrap()
                    .fabric()
                    .unwrap()
            }
            Err(error)
                if error
                    .downcast_ref::<crate::model_store::physical::FailedChecks>()
                    .is_some() =>
            {
                let project = fabric_verilog::project::Project::load(design).unwrap();
                let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
                let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
                elaborator.omit_index_copies = true;
                let blocks = elaborator
                    .elaborate_blocks(&project, &Default::default())
                    .unwrap();
                let scoped = crate::build::scoped::evaluate(&project, &blocks).unwrap();
                let cx = crate::build::BuildCx::for_compilation(&blocks, &registry)
                    .unwrap()
                    .with_scoped(&scoped);
                let model = crate::build::term_lower(&cx).unwrap();
                crate::build::expand::expand_derived(&model, &cx).unwrap()
            }
            Err(error) => panic!("build {}: {error:#}", design.display()),
        }
    }

    #[test]
    #[cfg(feature = "verilog")]
    fn binary_map_stale_route_index_rejects_coherent_map_replacement() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/binary-cable-shuffle/design.v");
        let mut fabric = load_fabric(&path);
        let index = validate_physical_routes(&fabric).unwrap();
        let start = fabric.binary_cable_position_maps["z_first"]
            .connector_a
            .clone();
        trace_physical_route_from_connector(&fabric, &index, &start, 0, 4).unwrap();
        let map = fabric
            .binary_cable_position_maps
            .get_mut("z_first")
            .unwrap();
        for strand in &mut map.strands {
            strand.b.position = strand.a.position;
        }
        let error = trace_physical_route_from_connector(&fabric, &index, &start, 0, 4).unwrap_err();
        assert!(
            error.to_string().contains("stale binary position maps"),
            "{error}"
        );
        fabric.binary_cable_position_maps.remove("z_first");
        let missing =
            trace_physical_route_from_connector(&fabric, &index, &start, 0, 4).unwrap_err();
        assert!(
            missing.to_string().contains("stale binary position maps"),
            "{missing}"
        );
    }

    #[test]
    fn validates_direct_route_with_typed_direct_role() {
        let fabric = direct_fabric();
        let index = validate_physical_routes(&fabric).expect("valid direct physical route");
        let route = trace_physical_route_for_connection(&fabric, &index, &fabric.connections[0])
            .expect("trace direct route");

        assert_eq!(route.end_port, "rack.target.p0");
        assert!(matches!(
            route.segments.as_slice(),
            [PhysicalRouteSegment::Cable {
                role: PhysicalCableRole::Direct,
                ..
            }]
        ));
    }

    #[test]
    fn rejects_malformed_explicit_connector_lengths_during_route_traversal() {
        for (left, right) in [
            (1.000_000_000_1, 1.000_000_000_1),
            (f64::NAN, f64::NAN),
            (1.0, f64::NAN),
            (1.0, 2.0),
        ] {
            let mut fabric = direct_fabric();
            fabric.connectors[0].length_m = Some(left);
            fabric.connectors[1].length_m = Some(right);

            let error = validate_physical_routes(&fabric)
                .expect_err("malformed explicit connector length must fail route validation");
            assert!(
                matches!(
                    error.reason,
                    PhysicalRouteFailure::InvalidCableLength { .. }
                ),
                "unexpected failure for {left:?}/{right:?}: {error}"
            );
        }
    }

    #[test]
    fn route_segment_keeps_missing_authored_length_distinct_from_minimum_reach() {
        let mut fabric = direct_fabric();
        fabric.connectors[0].length_m = None;
        fabric.connectors[0].position = Some(PositionDef {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        fabric.connectors[1].length_m = None;
        fabric.connectors[1].position = Some(PositionDef {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        });

        let index = validate_physical_routes(&fabric).expect("valid exact direct route");
        let route = trace_physical_route_for_connection(&fabric, &index, &fabric.connections[0])
            .expect("trace exact direct route");
        let [PhysicalRouteSegment::Cable { length, .. }] = route.segments.as_slice() else {
            panic!("expected one exact physical cable segment");
        };

        assert_eq!(
            *length, None,
            "geometry must not mint an authored stock length"
        );
        // Reach is a separate fact from the shared reach index.
        assert_eq!(
            reach_by_mate_key(&fabric).into_values().collect::<Vec<_>>(),
            vec![2_000_000_000]
        );
    }

    /// Exact reach per mate key from the shared `fabric_model::cable_reach`
    /// index, for fixtures whose connectors all carry exact positions.
    fn reach_by_mate_key(fabric: &FabricDef) -> BTreeMap<String, u64> {
        use fabric_model::cable_reach::{minimum_reach, two_ended_cables, CableReachIndex};
        let index = CableReachIndex::build(fabric).unwrap();
        two_ended_cables(fabric)
            .unwrap()
            .into_iter()
            .map(|cable| {
                let a = index
                    .connector_end(cable.a)
                    .unwrap()
                    .expect("exact position");
                let b = index
                    .connector_end(cable.b)
                    .unwrap()
                    .expect("exact position");
                (
                    cable.mate_key.to_owned(),
                    minimum_reach(&a, &b).minimum_reach().nm(),
                )
            })
            .collect()
    }

    #[test]
    fn mpo12_connector_mode_preserves_all_twelve_physical_positions() {
        let mut fabric = direct_fabric();
        for connector in &mut fabric.connectors {
            connector.connector_type = "Mpo12".into();
        }
        fabric.connections[0].positions = 12;

        let index = validate_physical_routes(&fabric).expect("valid MPO12 connector-mode route");
        let route = trace_physical_route_for_connection(&fabric, &index, &fabric.connections[0])
            .expect("trace MPO12 connector-mode route");

        assert_eq!(route.strands, 12);
    }

    #[test]
    fn raw_mpo12_route_remains_explicitly_diagnostic() {
        let mut fabric = direct_fabric();
        for connector in &mut fabric.connectors {
            connector.connector_type = "Mpo12".into();
        }
        fabric.connections[0].positions = 12;

        let fabric = Arc::new(fabric);
        let index =
            diagnose_physical_routes(Arc::clone(&fabric)).expect("diagnose raw MPO12 route");
        assert_eq!(
            index.connector_profile_status(),
            NoCheckedConnectorProfileCommitment {
                source: DiagnosticConnectorProfileSource::CurrentProcessDefault,
            }
        );

        let route = diagnose_physical_route_for_connection(&index, 0)
            .expect("trace diagnostic MPO12 route");
        assert_eq!(
            route.connector_profile_status(),
            index.connector_profile_status()
        );
        assert_eq!(route.route_for_diagnostic_rendering().strands, 12);

        let error = diagnose_physical_route_for_connection(&index, 1)
            .expect_err("foreign or stale connection ordinals must fail safely");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::DiagnosticConnectionOutOfRange {
                connection_index: 1,
                connection_count: 1,
            }
        ));
    }

    /// RT-ARCH-766 F3a: a two-ended OSFP copper DAC resolves its 16
    /// positions through the built-in catalog.
    #[test]
    fn connector_mode_osfp_dac_pair_validates() {
        let mut fabric = direct_fabric();
        for connector in &mut fabric.connectors {
            connector.connector_type = "Osfp".into();
            connector.medium = Some(CableMedium::Copper);
        }
        fabric.connections[0].positions = 16;
        fabric.connections[0].medium = CableMedium::Copper;
        validate_physical_routes(&fabric).unwrap_or_else(|error| panic!("{error}"));
    }

    /// RT-ARCH-766 F1: lowering's per-lane strand rule
    /// (`ConnectorSpec::lane_positions`) agrees with lane-mode route
    /// validation for every catalog profile with at least two active pairs.
    #[test]
    fn lane_mode_route_strands_match_lowering_for_every_catalog_profile() {
        let catalog = fabric_model::breakout::default_connector_catalog();
        let mut checked = 0;
        for (name, profile) in &catalog {
            let pairs = profile.active_pairs.len();
            // Lane mode traverses installed-transceiver faces, which are
            // optical; electrical cages carry no per-lane evidence here.
            if pairs < 2 || fabric_model::electrical_contacts::electrical_connector(name).is_ok() {
                continue;
            }
            let fabric = lane_mode_fabric(name, pairs as u32);
            let declared = fabric.connections[0].positions;
            let mut routed = Vec::new();
            validate_physical_routes_with_summary_and_catalog(
                &fabric,
                &catalog,
                |_, _, route, _| {
                    routed.push(route.strands);
                    Ok::<(), std::convert::Infallible>(())
                },
            )
            .unwrap_or_else(|error| panic!("{name} x{pairs}: {error}"));
            assert_eq!(routed, vec![declared; pairs], "{name}");
            checked += 1;
        }
        assert!(checked >= 4, "{checked} multi-pair profiles");
    }

    #[test]
    fn mpo12_lane_mode_uses_two_strands_per_pair_and_excludes_reserved_capacity() {
        let fabric = lane_mode_fabric("Mpo12", 4);
        let mut routed_strands = Vec::new();
        let connector_catalog = fabric_model::breakout::default_connector_catalog();
        let validation = validate_physical_routes_with_summary_and_catalog(
            &fabric,
            &connector_catalog,
            |_, _, route, _| {
                routed_strands.push(route.strands);
                Ok::<(), std::convert::Infallible>(())
            },
        )
        .expect("canonical four-pair MPO12 lane-mode routes");

        assert_eq!(validation.non_nvlink_connections, 4);
        assert_eq!(routed_strands, vec![2, 2, 2, 2]);
    }

    #[test]
    fn rejects_missing_whole_direct_pair() {
        let mut fabric = direct_fabric();
        fabric.connectors.clear();

        validate_physical_routes(&fabric)
            .expect_err("a logical connection must have a complete physical connector pair");
    }

    #[test]
    fn rejects_coherent_orphan_direct_pair() {
        let mut fabric = direct_fabric();
        let source = "rack.orphan-a.p0";
        let target = "rack.orphan-b.p0";
        let mate_key = "opaque orphan cable key";
        fabric.connectors.extend([
            connector(
                ConnectorId::direct_for_pair(source, target),
                Some(source),
                Some(mate_key),
            ),
            connector(
                ConnectorId::direct_for_pair(target, source),
                Some(target),
                Some(mate_key),
            ),
        ]);

        let error = validate_physical_routes(&fabric)
            .expect_err("a coherent physical pair without a logical connection is orphaned");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::OrphanCable { mate_key: ref key } if key == mate_key
        ));
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn shared_route_context_preserves_topology_conflict_and_projection_order() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fabric = load_fabric(&root.join("examples/designs/nvl72-gb200/design.v"));
        let context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        context.nvlink_projection().unwrap();
        validate_physical_routes_with_projection(&context).unwrap();
        let mut mixed = fabric.clone();
        let physical = load_fabric(&root.join("tests/fixtures/verilog/direct/design.v"));
        mixed.connectors = physical.connectors;
        let link = mixed
            .internal_topology
            .as_ref()
            .unwrap()
            .logical_links
            .get(0)
            .unwrap();
        mixed.connectors[0].bind_port = Some(link.from_port.to_string());
        mixed.connectors[1].bind_port = Some(link.to_port.to_string());
        let check = |fabric: &FabricDef, message: &str| {
            let expected = validate_physical_routes(fabric).unwrap_err().to_string();
            assert!(expected.contains(message), "{expected}");
            let context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(fabric);
            assert_eq!(
                validate_physical_routes_with_projection(&context)
                    .unwrap_err()
                    .to_string(),
                expected
            );
        };
        let mut invalid_topology = mixed.clone();
        invalid_topology
            .internal_topology
            .as_mut()
            .unwrap()
            .instances[0]
            .template
            .clear();
        check(&invalid_topology, "empty template provenance");
        let switch = mixed
            .switches
            .iter_mut()
            .chain(
                mixed
                    .groups
                    .iter_mut()
                    .flat_map(|group| &mut group.switches),
            )
            .find(|switch| switch.tier == "nvlink")
            .unwrap();
        switch.ports.push(fabric_model::PortDef {
            index: switch.num_ports,
            path: format!("{}/unbound", switch.path),
            direction: fabric_model::PortDirection::Fabric,
        });
        switch.num_ports += 1;
        mixed.validate_internal_topology().unwrap();
        assert_eq!(
            mixed.nvlink_projection().unwrap_err(),
            "NVLink boundary has missing chip ownership bindings"
        );
        check(&mixed, "logical-only NVLink terminal");
        let context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(&mixed);
        context.checked_topology().unwrap();
        assert!(validate_physical_routes_with_projection(&context)
            .unwrap_err()
            .to_string()
            .contains("logical-only NVLink terminal"));
    }

    #[test]
    fn shared_projection_preserves_route_errors_and_fresh_mutation_checks() {
        let mut fabric = direct_fabric();
        {
            let context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(&fabric);
            context.nvlink_projection().unwrap();
            validate_physical_routes_with_projection(&context).unwrap();
        }
        fabric.connectors.push(connector(
            ConnectorId::parse("authored-structural-face"),
            None,
            None,
        ));
        let expected = validate_physical_routes(&fabric).unwrap_err().to_string();
        let context = fabric_model::nvlink_projection::NvlinkProjectionContext::new(&fabric);
        context.nvlink_projection().unwrap();
        assert_eq!(
            validate_physical_routes_with_projection(&context)
                .unwrap_err()
                .to_string(),
            expected
        );
    }

    #[test]
    fn rejects_unkeyed_connector_even_when_it_is_not_bound() {
        let mut fabric = direct_fabric();
        fabric.connectors.push(connector(
            ConnectorId::parse("authored-structural-face"),
            None,
            None,
        ));

        let error = validate_physical_routes(&fabric)
            .expect_err("every physical connector must participate in one exact cable pair");
        assert!(matches!(error.reason, PhysicalRouteFailure::MissingMateKey));
    }

    #[test]
    fn native_nvlink_capabilities_do_not_require_mechanics_but_physical_connections_do() {
        let mut fabric = nvlink_fabric();
        fabric.switches[0].tier = "nvlink".into();
        let mut instances = Vec::new();
        for (owner, port, kind, component_kind) in [
            (
                "rack.compute.gpu0",
                "rack.compute.gpu0.nvlink_p0",
                NodeKind::Compute,
                "gpu_package",
            ),
            (
                "rack.switch",
                "rack.switch.p0",
                NodeKind::NvSwitch,
                "network_asic",
            ),
        ] {
            fabric
                .graph_hierarchy
                .push(fabric_model::GraphHierarchyNodeDef {
                    local_id: owner.into(),
                    path: owner.into(),
                    parent_path: None,
                    kind,
                    logical_plane_ordinal: None,
                    sibling_order: instances.len() as u32,
                    traversal_order: instances.len() as u32,
                });
            instances.push(serde_json::from_value(serde_json::json!({
                "owner_path": owner, "template": "explicit-chip",
                "topology": {"components": [{"id": "chip", "kind": component_kind,
                    "ports": ["p"], "port_modes": {"p": [{"protocol": "nvlink"}]}}], "links": []},
                "bindings": [{"endpoint": {"component": "chip", "port": "p"}, "fabric_port_path": port}]
            })).unwrap());
        }
        fabric.internal_topology = Some(fabric_model::internal_topology::InternalTopologyView {
            instances,
            hierarchy: fabric.graph_hierarchy.clone(),
            fabric_links: vec![fabric_model::internal_topology::InternalFabricLink {
                id: "declared-physical-cable".into(),
                from_port: "rack.compute.gpu0.nvlink_p0".into(),
                to_port: "rack.switch.p0".into(),
                medium: CableMedium::Copper,
                segment_cable_ids: Vec::new(),
                resources: Vec::new(),
            }],
            ..Default::default()
        });
        assert_eq!(fabric.nvlink_projection().unwrap().ports.len(), 2);
        validate_physical_routes(&fabric).expect("explicit physical pair remains valid");
        fabric.connectors.clear();
        validate_physical_routes(&fabric)
            .expect_err("typed chip capability cannot hide a missing physical connector pair");
        fabric.connections.clear();
        validate_physical_routes(&fabric).expect_err(
            "retained physical fabric-link declaration forbids coherent connector/connection deletion",
        );
        fabric
            .internal_topology
            .as_mut()
            .unwrap()
            .fabric_links
            .clear();
        let routes = validate_physical_routes_with_summary(&fabric)
            .expect("unused typed logical capability does not imply physical realization");
        assert_eq!(routes.nvlink_connections, 0);
        assert!(fabric.connectors.is_empty());
        fabric.internal_topology.as_mut().unwrap().instances[0]
            .bindings
            .clear();
        validate_physical_routes(&fabric)
            .expect_err("missing exact GPU ownership must not exempt a logical terminal");
    }

    #[test]
    fn rejects_nvlink_connection_with_missing_direct_pair() {
        let mut fabric = nvlink_fabric();
        fabric.connectors.clear();

        let error = validate_physical_routes(&fabric)
            .expect_err("an NVLink logical connection must refine to a direct physical pair");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
    }

    #[test]
    fn rejects_coherent_nvlink_logical_and_physical_pair_deletion() {
        let mut fabric = nvlink_fabric();
        fabric.connections.clear();
        fabric.connectors.clear();

        validate_physical_routes(&fabric).expect_err(
            "a declared compute NVLink port must remain refined after coherent row deletion",
        );
    }

    #[test]
    fn source_backed_validation_rejects_nvlink_logical_connection_deletion() {
        let mut fabric = nvlink_fabric();
        fabric.connections.clear();

        let error = validate_physical_routes(&fabric)
            .expect_err("source-backed validation must not infer logical NVLink edges from cables");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("no exact copper NVLink logical connection"),
            "{error}"
        );
    }

    /// Typed GPU-to-NVSwitch ports cannot escape NVLink refinement by
    /// changing medium: a fiber pair is refined as NVLink (RT-ARCH-766 F4
    /// reads the medium from the cable), so NVLink's own rules still apply.
    #[test]
    fn source_backed_typed_gpu_fiber_pair_is_still_refined_as_nvlink() {
        let mut fabric = nvlink_fabric();
        replace_compute_with_typed_gpu(&mut fabric);
        fabric.connections[0].medium = CableMedium::Fiber;
        for connector in &mut fabric.connectors {
            connector.medium = Some(CableMedium::Fiber);
        }
        validate_physical_routes(&fabric).expect("a fiber NVLink cable refines as NVLink");

        let mut renamed = fabric.clone();
        renamed.connectors[0].id = ConnectorId::parse("authored-nvlink-source");
        let error = validate_physical_routes(&renamed)
            .expect_err("a fiber NVLink pair still needs canonical direct connector identities");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));

        let mut disguised = fabric;
        disguised.connections[0].medium = CableMedium::Copper;
        let error = validate_physical_routes(&disguised)
            .expect_err("fiber connectors cannot refine a copper NVLink connection");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("connector medium is Some(Fiber)"),
            "{error}"
        );
    }

    #[test]
    fn materialized_typed_gpu_fiber_pair_is_still_refined_as_nvlink() {
        let mut fabric = nvlink_fabric();
        replace_compute_with_typed_gpu(&mut fabric);
        for connector in &mut fabric.connectors {
            connector.medium = Some(CableMedium::Fiber);
        }
        let mut cable = materialized_nvlink_cable(&fabric);
        cable.medium = CableMedium::Fiber;
        fabric.connections.clear();
        validate_materialized_physical_routes(&fabric, std::slice::from_ref(&cable))
            .expect("a materialized fiber NVLink cable refines as NVLink");

        let mut renamed = fabric;
        renamed.connectors[0].id = ConnectorId::parse("authored-nvlink-source");
        cable.connector_a = renamed.connectors[0].id.clone();
        let error = validate_materialized_physical_routes(&renamed, &[cable]).expect_err(
            "a materialized fiber NVLink pair still needs canonical direct connector identities",
        );
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
    }

    #[test]
    fn materialized_validation_preserves_exact_whole_nanometer_lengths() {
        let mut fabric = nvlink_fabric();
        for connector in &mut fabric.connectors {
            connector.length_m = Some(0.37);
        }
        let mut cable = materialized_nvlink_cable(&fabric);
        cable.length_m = Some(0.37);
        fabric.connections.clear();

        validate_materialized_physical_routes(&fabric, std::slice::from_ref(&cable))
            .expect("exact positive whole-nanometer source length");

        let mut missing_source_lengths = fabric.clone();
        for connector in &mut missing_source_lengths.connectors {
            connector.length_m = None;
        }
        let mut fractional_nanometer = cable.clone();
        fractional_nanometer.length_m = Some(0.375_000_000_1);
        let error = validate_materialized_physical_routes(
            &missing_source_lengths,
            std::slice::from_ref(&fractional_nanometer),
        )
        .expect_err("materialized rows cannot mint fractional-nanometer connector evidence");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(error.to_string().contains("nanometers"), "{error}");

        let mut contradictory = fabric.clone();
        contradictory.connectors[1].length_m = Some(0.38);
        let error =
            validate_materialized_physical_routes(&contradictory, std::slice::from_ref(&cable))
                .expect_err("the two source connector lengths must be one canonical pair fact");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("mate-pair connector lengths disagree"),
            "{error}"
        );

        for length_m in [f64::NAN, f64::INFINITY, 0.0, -0.375] {
            let mut mutated = cable.clone();
            mutated.length_m = Some(length_m);
            let error = validate_materialized_physical_routes(&fabric, &[mutated])
                .expect_err("materialized cable length must be finite and positive");
            assert!(matches!(
                error.reason,
                PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
            ));
            assert!(error.to_string().contains("finite and positive"), "{error}");
        }

        let mut mismatched = cable;
        mismatched.length_m = Some(0.38);
        let error = validate_materialized_physical_routes(&fabric, &[mismatched])
            .expect_err("materialized cable length must preserve the exact source value");
        assert!(
            error.to_string().contains("exact source connector length"),
            "{error}"
        );
    }

    #[test]
    fn materialized_validation_requires_nonempty_unique_public_cable_ids() {
        let mut fabric = nvlink_fabric();
        let cable = materialized_nvlink_cable(&fabric);
        fabric.connections.clear();

        let mut empty_id = cable.clone();
        empty_id.id.clear();
        let error = validate_materialized_physical_routes(&fabric, &[empty_id])
            .expect_err("every materialized cable row requires a public cable identity");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(
            error.to_string().contains("empty public cable identity"),
            "{error}"
        );

        let duplicate_id = cable.clone();
        let error = validate_materialized_physical_routes(&fabric, &[cable, duplicate_id])
            .expect_err("public cable identities must be globally unique");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("duplicate materialized public cable identity"),
            "{error}"
        );
    }

    #[test]
    fn materialized_validation_rejects_duplicate_and_wrong_medium_cable_rows() {
        let mut fabric = nvlink_fabric();
        let cable = materialized_nvlink_cable(&fabric);
        fabric.connections.clear();

        let mut duplicate = cable.clone();
        duplicate.id = "duplicate-materialized-nvlink-cable".to_string();
        let error = validate_materialized_physical_routes(&fabric, &[cable.clone(), duplicate])
            .expect_err(
                "each connector endpoint must belong to exactly one materialized cable row",
            );
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(error.to_string().contains("reuses an endpoint"), "{error}");

        let mut wrong_medium = cable.clone();
        wrong_medium.id = "wrong-medium-materialized-cable".to_string();
        wrong_medium.medium = CableMedium::Fiber;
        let error = validate_materialized_physical_routes(&fabric, &[wrong_medium, cable])
            .expect_err("a duplicate row with the wrong medium cannot witness a connector pair");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidMaterializedCableEvidence { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("exact mate, peer, strand, and medium evidence"),
            "{error}"
        );
    }

    #[test]
    fn rejects_nvlink_endpoint_outside_typed_port_inventories() {
        let mut fabric = nvlink_fabric();
        fabric.switches[0].ports.clear();

        validate_physical_routes(&fabric)
            .expect_err("a coherent NVLink pair cannot terminate outside typed inventories");
    }

    #[test]
    fn accepts_authoritatively_typed_gpu_port_inventory() {
        let mut fabric = nvlink_fabric();
        replace_compute_with_typed_gpu(&mut fabric);

        validate_physical_routes(&fabric)
            .expect("typed GPU switch ports remain valid NVLink endpoint inventory");
    }

    #[test]
    fn rejects_extra_nvlink_pair() {
        let mut fabric = nvlink_fabric();
        let source = "rack.compute.gpu1.nvlink_p0";
        let target = "rack.switch.p1";
        let mate_key = "opaque extra nvlink cable key";
        let mut source_connector = connector(
            ConnectorId::direct_for_pair(source, target),
            Some(source),
            Some(mate_key),
        );
        source_connector.connector_type = "Simplex".to_string();
        source_connector.medium = Some(CableMedium::Copper);
        let mut target_connector = connector(
            ConnectorId::direct_for_pair(target, source),
            Some(target),
            Some(mate_key),
        );
        target_connector.connector_type = "Simplex".to_string();
        target_connector.medium = Some(CableMedium::Copper);
        fabric
            .connectors
            .extend([source_connector, target_connector]);

        let error = validate_physical_routes(&fabric)
            .expect_err("an NVLink pair without one logical connection is orphaned");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::OrphanCable { mate_key: ref key } if key == mate_key
        ));
    }

    #[test]
    fn rejects_mutated_nvlink_pair() {
        let mut wrong_type = nvlink_fabric();
        for connector in &mut wrong_type.connectors {
            connector.connector_type = "LcDuplex".to_string();
        }
        let error = validate_physical_routes(&wrong_type)
            .expect_err("NVLink requires exact Simplex physical connectors");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));

        let mut wrong_id = nvlink_fabric();
        wrong_id.connectors[0].id = ConnectorId::parse("authored-nvlink-source");
        let error = validate_physical_routes(&wrong_id)
            .expect_err("NVLink requires canonical direct connector identities");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));

        let mut wrong_strands = nvlink_fabric();
        wrong_strands.connections[0].positions = 2;
        let error = validate_physical_routes(&wrong_strands)
            .expect_err("NVLink requires exactly one logical and physical strand");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidNvlinkRefinement { .. }
        ));
    }

    #[test]
    fn accepts_custom_opaque_nvlink_mate_key() {
        let fabric = nvlink_fabric();

        validate_physical_routes(&fabric)
            .expect("NVLink refinement must use mate-key equality, not a naming heuristic");
    }

    #[test]
    fn rejects_mated_connector_without_exact_medium() {
        let mut fabric = direct_fabric();
        fabric.connectors[0].medium = None;

        let error = validate_physical_routes(&fabric)
            .expect_err("mated cable connectors must carry exact medium evidence");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MissingCableMedium
        ));
        assert_eq!(error.connector_id, Some(fabric.connectors[0].id.clone()));
    }

    #[test]
    fn validates_straight_reverse_shuffle_and_breakout_wiring() {
        let fixtures = [
            (
                WiringPattern::Named(WiringPatternName::StraightThrough),
                4,
                4,
                1,
                1,
                "Mpo8",
                "Mpo8",
            ),
            (
                WiringPattern::Named(WiringPatternName::Reverse),
                4,
                4,
                1,
                2,
                "Mpo8",
                "Mpo8",
            ),
            (
                WiringPattern::Structured(WiringPatternStructured::Shuffle {
                    mapping: vec![3, 2, 0, 1],
                }),
                4,
                4,
                2,
                0,
                "Mpo8",
                "Mpo8",
            ),
            (
                WiringPattern::Structured(WiringPatternStructured::Breakout {
                    ratio: "1:4".to_string(),
                }),
                1,
                4,
                0,
                0,
                "Mpo8",
                "LcDuplex",
            ),
        ];

        for (wiring, positions, back_positions, front, back, front_connector, back_connector) in
            fixtures
        {
            let fabric = panel_route_fabric_with_connector_types(
                wiring,
                positions,
                back_positions,
                front,
                back,
                front_connector,
                back_connector,
            );
            let index = validate_physical_routes(&fabric).expect("valid authored panel route");
            let route =
                trace_physical_route_for_connection(&fabric, &index, &fabric.connections[0])
                    .expect("trace authored panel route");
            assert_eq!(route.end_port, "rack.target.p0");
            assert_eq!(route.segments.len(), 3);
        }
    }

    fn authored_terminal_route_fabric() -> FabricDef {
        let mut fabric = two_panel_route_fabric();
        for panel in &mut fabric.panels {
            panel.front_ports = Some(vec![format!("{}/external", panel.id)]);
            panel.back_ports = Some(vec![format!("{}/internal", panel.id)]);
        }
        for (ordinal, connector) in fabric.connectors.iter_mut().enumerate() {
            if let ConnectorId::PanelFace(face) = &connector.id {
                let terminal = match face.side {
                    PanelSide::Front => "external",
                    PanelSide::Back => "internal",
                };
                connector.bind_port = Some(format!("{}/{terminal}", face.panel_path));
                connector.id =
                    ConnectorId::Opaque(format!("physical-cable-end-{ordinal}").into_boxed_str());
            }
        }
        fabric
    }

    #[test]
    fn authored_route_segment_membership_is_exact_and_order_independent() {
        let mut fabric = authored_terminal_route_fabric();
        for connector in &mut fabric.connectors {
            connector.authored_cable_id =
                Some(format!("authored-{}", connector.mate_key.as_ref().unwrap()));
        }
        fabric.connections[0].segment_cable_ids = vec![
            "authored-patch-source".into(),
            "authored-trunk".into(),
            "authored-patch-target".into(),
        ];
        validate_physical_routes(&fabric).unwrap();
        fabric.connections[0].segment_cable_ids.reverse();
        validate_physical_routes(&fabric)
            .expect("membership is unordered, route traversal supplies order");
        for members in [
            vec![],
            vec!["authored-patch-source"],
            vec![
                "authored-patch-source",
                "authored-trunk",
                "authored-patch-target",
                "extra",
            ],
            vec![
                "authored-patch-source",
                "authored-trunk",
                "authored-patch-target",
                "authored-trunk",
            ],
        ] {
            let mut invalid = fabric.clone();
            invalid.connections[0].segment_cable_ids =
                members.into_iter().map(str::to_owned).collect();
            assert!(
                validate_physical_routes(&invalid).is_err(),
                "must reject missing/extra/duplicate authored route membership: {:?}",
                invalid.connections[0].segment_cable_ids
            );
        }
        let mut invalid = fabric.clone();
        invalid.connectors[0].authored_cable_id = None;
        assert!(
            validate_physical_routes(&invalid).is_err(),
            "one-sided identity cannot bypass membership"
        );
        let mut mixed = fabric.clone();
        mixed.connectors[0].authored_cable_id = None;
        mixed.connectors[1].authored_cable_id = None;
        mixed.connections[0].segment_cable_ids.clear();
        assert!(
            validate_physical_routes(&mixed).is_err(),
            "partly explicit routes cannot erase membership"
        );
        let mut duplicate = fabric.clone();
        for connector in &mut duplicate.connectors[2..4] {
            connector.authored_cable_id = Some("authored-patch-source".into());
        }
        assert!(
            validate_physical_routes(&duplicate).is_err(),
            "distinct mate pairs cannot share authored identity"
        );
        let mut invalid = fabric;
        invalid.connectors[0].authored_cable_id = Some("wrong".into());
        assert!(
            validate_physical_routes(&invalid).is_err(),
            "mate ends must agree"
        );
    }

    #[test]
    fn authored_panel_terminals_trace_actual_cable_connectors_and_roles() {
        let fabric = authored_terminal_route_fabric();
        let validation = validate_physical_routes_with_summary(&fabric).unwrap();
        assert_eq!(validation.through_panel_connections, 1);
        let index = validate_physical_routes(&fabric).unwrap();
        let route =
            trace_physical_route_for_connection(&fabric, &index, &fabric.connections[0]).unwrap();
        assert_eq!(route.end_port, "rack.target.p0");
        assert_eq!(route.segments.len(), 5);
        let roles: Vec<_> = route
            .segments
            .iter()
            .filter_map(PhysicalRouteSegment::cable_role)
            .collect();
        assert_eq!(
            roles,
            vec![
                PhysicalCableRole::PatchSrc,
                PhysicalCableRole::Trunk,
                PhysicalCableRole::PatchDst
            ]
        );
        match &route.segments[1] {
            PhysicalRouteSegment::PanelCross {
                connector_a,
                connector_b,
                ..
            } => {
                assert_eq!(connector_a.to_string(), "physical-cable-end-1");
                assert_eq!(connector_b.to_string(), "physical-cable-end-2");
            }
            other => panic!("expected exact panel crossing, got {other:?}"),
        }
        let mut connector_only = fabric;
        connector_only.connections.clear();
        validate_physical_routes(&connector_only)
            .expect("bound panel terminals are not logical route starts");
    }

    #[test]
    fn authored_panel_terminals_reject_missing_conflicting_and_duplicate_bindings() {
        let mut missing = authored_terminal_route_fabric();
        missing.connectors[2].bind_port = None;
        assert!(validate_physical_routes(&missing).is_err());
        let mut duplicate = authored_terminal_route_fabric();
        duplicate.connectors[2].bind_port = duplicate.connectors[1].bind_port.clone();
        assert!(validate_physical_routes(&duplicate).is_err());
        let mut ambiguous = authored_terminal_route_fabric();
        ambiguous.panels[1].front_ports = ambiguous.panels[0].front_ports.clone();
        assert!(validate_physical_routes(&ambiguous).is_err());
        let mut malformed = authored_terminal_route_fabric();
        malformed.panels[0].back_ports = None;
        assert!(validate_physical_routes(&malformed).is_err());
    }

    #[test]
    fn route_summary_distinguishes_complete_and_incomplete_panel_shapes() {
        let direct = validate_physical_routes_with_summary(&direct_fabric())
            .expect("valid direct route summary");
        assert_eq!(direct.non_nvlink_connections, 1);
        assert_eq!(direct.direct_connections, 1);
        assert_eq!(direct.through_panel_connections, 0);
        assert_eq!(direct.nvlink_connections, 0);

        let panel = validate_physical_routes_with_summary(&panel_route_fabric(
            WiringPattern::Named(WiringPatternName::StraightThrough),
            1,
            1,
            0,
            0,
        ))
        .expect("valid through-panel route summary");
        assert_eq!(panel.non_nvlink_connections, 1);
        assert_eq!(panel.direct_connections, 0);
        assert_eq!(panel.through_panel_connections, 0);
        assert_eq!(panel.nvlink_connections, 0);

        let routed = validate_physical_routes_with_summary(&two_panel_route_fabric())
            .expect("valid two-panel route summary");
        assert_eq!(routed.non_nvlink_connections, 1);
        assert_eq!(routed.direct_connections, 0);
        assert_eq!(routed.through_panel_connections, 1);
        assert_eq!(routed.nvlink_connections, 0);

        let nvlink = validate_physical_routes_with_summary(&nvlink_fabric())
            .expect("valid NVLink route summary");
        assert_eq!(nvlink.non_nvlink_connections, 0);
        assert_eq!(nvlink.through_panel_connections, 0);
        assert_eq!(nvlink.nvlink_connections, 1);
    }

    #[test]
    fn validated_segment_visitor_reports_exact_roles_and_physical_inventory() {
        let connector_catalog = fabric_model::breakout::default_connector_catalog();
        let mut fabric = two_panel_route_fabric();
        for (connector, x) in fabric
            .connectors
            .iter_mut()
            .zip([0.0, 1.001, 0.0, 2.0, 0.0, 0.5])
        {
            connector.position = Some(PositionDef { x, y: 0.0, z: 0.0 });
        }
        let mut observed = Vec::new();
        let cable_count = visit_validated_physical_cable_segments_with_catalog(
            &fabric,
            &connector_catalog,
            |ordinal, _, segment| {
                observed.push((ordinal, segment.role, segment.mate_key.to_string()));
                Ok(())
            },
        )
        .expect("visit exact through-panel segments");
        assert_eq!(cable_count, 3);
        assert_eq!(
            observed,
            vec![
                (0, PhysicalCableRole::PatchSrc, "patch-source".into()),
                (0, PhysicalCableRole::Trunk, "trunk".into()),
                (0, PhysicalCableRole::PatchDst, "patch-target".into()),
            ]
        );
        let reach = reach_by_mate_key(&fabric);
        assert_eq!(
            [reach["patch-source"], reach["trunk"], reach["patch-target"]],
            [1_001_000_000, 2_000_000_000, 500_000_000]
        );

        let mut lane_visits = 0usize;
        let lane_cables = visit_validated_physical_cable_segments_with_catalog(
            &lane_mode_fabric("Mpo12", 4),
            &connector_catalog,
            |_, _, segment| {
                assert_eq!(segment.mate_key, "mpo12-lane-cable");
                lane_visits += 1;
                Ok(())
            },
        )
        .expect("visit lane-mode segments");
        assert_eq!(lane_cables, 1);
        assert_eq!(
            lane_visits, 4,
            "one physical cable is revisited through four logical lanes"
        );

        let mut nvlink = nvlink_fabric();
        nvlink.connectors[0].position = Some(PositionDef {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        nvlink.connectors[1].position = Some(PositionDef {
            x: 0.0,
            y: 0.61,
            z: 0.0,
        });
        let mut nvlink_segment = None;
        let nvlink_cables = visit_validated_physical_cable_segments_with_catalog(
            &nvlink,
            &connector_catalog,
            |ordinal, connection, segment| {
                assert_eq!(connection.medium, CableMedium::Copper);
                nvlink_segment = Some((ordinal, segment.role, segment.mate_key.to_string()));
                Ok(())
            },
        )
        .expect("visit exact NVLink segment");
        assert_eq!(nvlink_cables, 1);
        assert_eq!(
            nvlink_segment,
            Some((
                0,
                PhysicalCableRole::Direct,
                "authored opaque nvlink cable key".into(),
            ))
        );
        assert_eq!(
            reach_by_mate_key(&nvlink)["authored opaque nvlink cable key"],
            610_000_000
        );
    }

    #[test]
    fn route_validation_uses_one_indexed_panel_lookup_per_crossing() {
        let mut fabric = two_panel_route_fabric();
        for index in 0..128 {
            fabric.panels.push(panel(
                &format!("unrelated-panel-{index}"),
                1,
                1,
                Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
            ));
        }

        let validation = validate_physical_routes_with_summary(&fabric).unwrap();
        assert_eq!(validation.panel_lookup_count, 2);
    }

    #[test]
    fn diagnostic_tracer_builds_one_panel_index_and_matches_per_call_routes() {
        let fabric = std::sync::Arc::new(two_panel_route_fabric());
        let index = DiagnosticConnectorIndex::diagnose_fabric_using_current_process_defaults(
            std::sync::Arc::clone(&fabric),
        )
        .unwrap();
        let ports: Vec<&str> = fabric
            .connections
            .iter()
            .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
            .collect();
        assert!(!fabric.connections.is_empty());

        // Independent recomputation: every route from the per-call API, one index build each.
        let before = PANEL_INDEX_BUILDS.with(|count| count.get());
        let per_call_connections: Vec<_> = (0..fabric.connections.len())
            .map(|i| diagnose_physical_route_for_connection(&index, i).unwrap())
            .collect();
        let per_call_ports: Vec<_> = ports
            .iter()
            .map(|port| diagnose_physical_route_for_port(&index, port).unwrap())
            .collect();
        let per_call_builds = PANEL_INDEX_BUILDS.with(|count| count.get()) - before;
        assert_eq!(per_call_builds, fabric.connections.len() + ports.len());

        let before = PANEL_INDEX_BUILDS.with(|count| count.get());
        let tracer = DiagnosticRouteTracer::new(&index).unwrap();
        for (i, expected) in per_call_connections.iter().enumerate() {
            let route = tracer.connection(i).unwrap();
            assert_eq!(
                format!("{:?}", route.route_for_diagnostic_rendering()),
                format!("{:?}", expected.route_for_diagnostic_rendering())
            );
        }
        for (port, expected) in ports.iter().zip(&per_call_ports) {
            let route = tracer.port(port).unwrap();
            assert_eq!(
                route.map(|r| format!("{:?}", r.route_for_diagnostic_rendering())),
                expected
                    .as_ref()
                    .map(|r| format!("{:?}", r.route_for_diagnostic_rendering()))
            );
        }
        assert_eq!(PANEL_INDEX_BUILDS.with(|count| count.get()) - before, 1);
    }

    #[test]
    fn supplied_connector_catalog_controls_route_geometry_behaviorally() {
        let mut fabric = lane_mode_fabric("Mpo12", 4);
        for connector in &mut fabric.connectors {
            connector.connector_type = "CustomMpo12".to_string();
        }
        for transceiver in &mut fabric.transceivers {
            transceiver.connector_types = vec!["CustomMpo12".to_string()];
        }

        let default_catalog = fabric_model::breakout::default_connector_catalog();
        let default_error = validate_physical_routes_with_summary_and_catalog(
            &fabric,
            &default_catalog,
            |_, _, _, _| Ok::<(), std::convert::Infallible>(()),
        )
        .expect_err("the process default must not silently recognize a caller alias");
        assert!(matches!(
            default_error,
            PhysicalRouteValidationError::Route(PhysicalRouteError {
                reason: PhysicalRouteFailure::ConnectorIndex { .. },
                ..
            })
        ));

        let mut supplied_catalog = default_catalog;
        supplied_catalog.insert("CustomMpo12".to_string(), supplied_catalog["Mpo12"].clone());
        validate_physical_routes_with_summary_and_catalog(
            &fabric,
            &supplied_catalog,
            |_, _, route, _| {
                assert_eq!(route.strands, 2);
                Ok::<(), std::convert::Infallible>(())
            },
        )
        .expect("route traversal must use the exact supplied catalog snapshot");
    }

    /// The native panel-breakout fixture. Native Verilog authors no device
    /// coordinates, so each switch and compute gets a distinct test-only
    /// `position_3d` before materializing: the device-position rejection needs
    /// a value to change. These are test inputs, not hardware facts.
    #[cfg(feature = "verilog")]
    fn breakout_rendering_fixture() -> (FabricDef, MaterializedView) {
        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/panel-breakout/design.v");
        let mut fabric = load_fabric(&design);
        let place = |ordinal: usize| PositionDef {
            x: 0.5 * ordinal as f64,
            y: 1.0,
            z: 0.25,
        };
        let mut ordinal = 0;
        for switch in &mut fabric.switches {
            switch.position_3d = Some(place(ordinal));
            ordinal += 1;
        }
        for compute in &mut fabric.computes {
            compute.position_3d = Some(place(ordinal));
            ordinal += 1;
        }
        let materialized = crate::materialization::materialize(&fabric, Default::default())
            .expect("materialize native panel-breakout fixture");
        (fabric, materialized)
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn diagnostic_rendering_context_rejects_foreign_projection_metadata() {
        let (fabric, materialized) = breakout_rendering_fixture();
        diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(materialized.clone()),
            Default::default(),
        )
        .expect("unmodified projection must bind");

        let mut foreign = materialized.clone();
        foreign.panels[0].rack_id.push_str(".foreign");
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("foreign panel ownership must not bind");
        assert!(error.to_string().contains("panel"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.panels[0]
            .ports_front
            .push("forged-panel-port".to_string());
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("foreign panel port projection must not bind");
        assert!(error.to_string().contains("panel"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.panels[0].front_connector = None;
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("omitting an explicit panel face override must not bind as equivalent");
        assert!(error.to_string().contains("panel"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.panels[0].back_connector = Some("Mpo16".to_string());
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("a foreign panel back-face declaration must not bind");
        assert!(error.to_string().contains("panel"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.devices[0].tier = Some("foreign-tier".to_string());
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("foreign device tier must not bind");
        assert!(error.to_string().contains("device"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.devices[0].rack_id = Some("foreign-rack".to_string());
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("foreign device rack ownership must not bind");
        assert!(error.to_string().contains("device"), "{error:#}");

        let mut foreign = materialized.clone();
        foreign.devices[0]
            .position
            .as_mut()
            .expect("fixture device position")
            .x += 1.0;
        let error = diagnose_source_rendering_context(
            fabric.clone(),
            Arc::new(foreign),
            Default::default(),
        )
        .expect_err("foreign device position must not bind");
        assert!(error.to_string().contains("device"), "{error:#}");

        let mut foreign = materialized;
        foreign.cables[0].cable_class = Some("forged-class".to_string());
        let error =
            diagnose_source_rendering_context(fabric, Arc::new(foreign), Default::default())
                .expect_err("foreign cable classification must not bind");
        assert!(error.to_string().contains("class or weight"), "{error:#}");
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn rendering_context_rejects_same_rows_in_a_foreign_order() {
        let (fabric, mut materialized) = breakout_rendering_fixture();
        materialized.connectors.swap(0, 1);

        let error =
            diagnose_source_rendering_context(fabric, Arc::new(materialized), Default::default())
                .expect_err("foreign connector ordering must not produce a mixed DTO");
        assert!(
            error.to_string().contains("connector at ordinal"),
            "{error:#}"
        );
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn a_materialized_cable_states_the_polarity_of_its_one_cable_connection_and_nothing_else() {
        // RT-ARCH-817: a cable's manufactured type reaches the materialized cable only through a
        // connection that is exactly that one cable with a stated type; it is never guessed for a
        // cable inside a longer passive path.
        let (mut fabric, base) = breakout_rendering_fixture();
        assert!(base.cables.iter().all(|cable| cable.polarity.is_none()));
        // Every connection of the fixture crosses a panel: cut one down to its first cable.
        let one = fabric
            .connections
            .iter()
            .position(|connection| connection.segment_cable_ids.len() > 1)
            .expect("the fixture has a connection of several cables");
        fabric.connections[one].segment_cable_ids.truncate(1);
        let cable_id = fabric.connections[one].segment_cable_ids[0].clone();
        fabric.connections[one].polarity = Some(fabric_model::PolarityType::TypeB);
        // A connection of several cables that claims a type is not read for any of its cables.
        for connection in &mut fabric.connections {
            if connection.segment_cable_ids.len() > 1 {
                connection.polarity = Some(fabric_model::PolarityType::TypeC);
            }
        }
        let view = crate::materialization::materialize(&fabric, Default::default())
            .expect("materialize with a stated type");
        let typed: Vec<_> = view
            .cables
            .iter()
            .filter(|cable| cable.polarity.is_some())
            .collect();
        assert_eq!(typed.len(), 1, "{typed:?}");
        assert_eq!(typed[0].mate_key, cable_id);
        assert_eq!(typed[0].polarity, Some(fabric_model::PolarityType::TypeB));
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn source_rendering_context_binds_canonical_whole_nanometer_lengths() {
        let (mut authored, _) = breakout_rendering_fixture();
        let authored_mate_key = authored.connectors[0]
            .mate_key
            .clone()
            .expect("fixture connector is cabled");
        for connector in &mut authored.connectors {
            if connector.mate_key.as_deref() == Some(authored_mate_key.as_str()) {
                connector.length_m = Some(1.000_000_000_1);
            }
        }
        let error = crate::materialization::materialize(&authored, Default::default())
            .expect_err("sub-nanometer authored lengths must fail before rendering");
        assert!(error.to_string().contains("nanometers"), "{error}");

        let (mut inferred, _) = breakout_rendering_fixture();
        let inferred_mate_key = inferred.connectors[0]
            .mate_key
            .clone()
            .expect("fixture connector is cabled");
        let endpoint_indices = inferred
            .connectors
            .iter()
            .enumerate()
            .filter_map(|(index, connector)| {
                (connector.mate_key.as_deref() == Some(inferred_mate_key.as_str())).then_some(index)
            })
            .collect::<Vec<_>>();
        assert_eq!(endpoint_indices.len(), 2);
        inferred.connectors[endpoint_indices[0]].length_m = None;
        inferred.connectors[endpoint_indices[0]].position = Some(PositionDef {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        inferred.connectors[endpoint_indices[1]].length_m = None;
        inferred.connectors[endpoint_indices[1]].position = Some(PositionDef {
            x: 1.0,
            y: 1.0,
            z: 0.0,
        });
        let inferred_mv = crate::materialization::materialize(&inferred, Default::default())
            .expect("materialize inferred");
        let inferred_cable_index = inferred_mv
            .cables
            .iter()
            .position(|cable| cable.mate_key == inferred_mate_key)
            .expect("inferred cable");
        assert_eq!(
            inferred_mv.cables[inferred_cable_index]
                .length_m
                .unwrap()
                .to_bits(),
            1.414_213_563_f64.to_bits()
        );
        diagnose_source_rendering_context(
            inferred.clone(),
            Arc::new(inferred_mv.clone()),
            Default::default(),
        )
        .expect("the smallest sufficient inferred whole-centimeter projection must bind");

        let mut forged = inferred_mv;
        forged.cables[inferred_cable_index].length_m = Some(1.43);
        let error =
            diagnose_source_rendering_context(inferred, Arc::new(forged), Default::default())
                .expect_err("a different finite inferred length must not bind");
        assert!(error.to_string().contains("length projection"), "{error:#}");
    }

    #[test]
    fn authored_patch_roles_do_not_flip_when_traced_from_the_destination() {
        let fabric = panel_route_fabric(
            WiringPattern::Named(WiringPatternName::StraightThrough),
            1,
            1,
            0,
            0,
        );
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid panel index");
        let route = trace_physical_route_for_port(&fabric, &index, "rack.target.p0")
            .expect("trace destination")
            .expect("connected destination");
        let roles = route
            .segments
            .iter()
            .filter_map(PhysicalRouteSegment::cable_role)
            .collect::<Vec<_>>();

        assert_eq!(
            roles,
            vec![PhysicalCableRole::PatchDst, PhysicalCableRole::PatchSrc]
        );
    }

    #[test]
    fn rejects_downstream_medium_change_without_authored_conversion() {
        let mut fabric = panel_route_fabric(
            WiringPattern::Named(WiringPatternName::StraightThrough),
            1,
            1,
            0,
            0,
        );
        fabric.connectors[2].medium = Some(CableMedium::Copper);
        fabric.connectors[3].medium = Some(CableMedium::Copper);

        let error = validate_physical_routes(&fabric)
            .expect_err("an authored panel crossing cannot silently change cable medium");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MediumMismatch {
                actual: CableMedium::Copper,
                expected: CableMedium::Fiber,
            }
        ));
    }

    #[test]
    fn breakout_front_lane_partitions_by_back_active_pair_capacity() {
        let fabric = breakout_panel_faces("Mpo16", "Mpo8");
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid typed breakout index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)
            .expect("valid typed breakout panel");
        let front = ConnectorId::panel_face_at("rack.breakout", 0, PanelSide::Front);

        for lane in 0..8 {
            let (crossed, mapped_lane, _) =
                panel_cross_for_lane(&front, lane, &panels, &index, None)
                    .expect("map one exact MPO16 active pair");
            assert_eq!(mapped_lane, lane % 4, "front lane {lane}");
            assert!(
                matches!(
                    &crossed,
                    ConnectorId::PanelFace(face)
                        if face.side == PanelSide::Back && face.position == lane / 4
                ),
                "front lane {lane} crossed to {crossed}"
            );
        }
    }

    #[test]
    fn breakout_back_lane_restores_cumulative_front_offset() {
        let fabric = breakout_panel_faces("Mpo16", "Mpo8");
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid typed breakout index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)
            .expect("valid typed breakout panel");

        for back_position in 0..2 {
            let back = ConnectorId::panel_face_at("rack.breakout", back_position, PanelSide::Back);
            for local_lane in 0..4 {
                let (crossed, mapped_lane, _) =
                    panel_cross_for_lane(&back, local_lane, &panels, &index, None)
                        .expect("restore one exact MPO16 active-pair ordinal");
                assert_eq!(
                    mapped_lane,
                    back_position * 4 + local_lane,
                    "back position {back_position}, local lane {local_lane}"
                );
                assert!(
                    matches!(
                        &crossed,
                        ConnectorId::PanelFace(face)
                            if face.side == PanelSide::Front && face.position == 0
                    ),
                    "back position {back_position}, local lane {local_lane} crossed to {crossed}"
                );
            }
        }
    }

    #[test]
    fn rejects_non_conserving_breakout_active_pair_capacity() {
        let fabric = breakout_panel_faces("Mpo8", "Mpo8");
        let index =
            ConnectorIndex::build(&fabric.connectors).expect("catalog-valid connector index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)
            .expect("positionally valid breakout panel");
        let front = ConnectorId::panel_face_at("rack.breakout", 0, PanelSide::Front);

        let error = panel_cross_for_lane(&front, 0, &panels, &index, None)
            .expect_err("4 active pairs cannot refine into 2 groups of 4 active pairs");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidLaneMapping { ref detail }
                if detail.contains("active-pair capacity")
        ));
    }

    #[test]
    fn breakout_lane_ordinal_selects_its_exact_back_face() {
        let fabric = panel_route_fabric_with_connector_types(
            WiringPattern::Structured(WiringPatternStructured::Breakout {
                ratio: "1:4".to_string(),
            }),
            1,
            4,
            0,
            3,
            "Mpo8",
            "LcDuplex",
        );
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid breakout index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors).unwrap();
        let source_peer = ConnectorId::panel_face_at("rack.panel", 0, PanelSide::Front);
        let (crossed, mapped_lane, _) =
            panel_cross_for_lane(&source_peer, 3, &panels, &index, None)
                .expect("map fourth breakout lane");

        assert_eq!(mapped_lane, 0);
        assert!(matches!(
            crossed,
            ConnectorId::PanelFace(face) if face.position == 3
        ));
    }

    #[test]
    fn rejects_missing_opposite_face_and_missing_panel_mate() {
        let mut missing_face = panel_route_fabric(
            WiringPattern::Named(WiringPatternName::StraightThrough),
            1,
            1,
            0,
            0,
        );
        missing_face.connectors.truncate(2);
        let index = ConnectorIndex::build(&missing_face.connectors).expect("valid partial index");
        let source = &missing_face.connectors[index.by_port["rack.source.p0"].connector_index];
        let error = trace_physical_route_from_connector(&missing_face, &index, &source.id, 0, 1)
            .expect_err("missing opposite face must fail");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MissingOppositeFace { .. }
        ));

        let mut missing_mate = panel_route_fabric(
            WiringPattern::Named(WiringPatternName::StraightThrough),
            1,
            1,
            0,
            0,
        );
        missing_mate.connectors.pop();
        missing_mate.connectors[2].mate_key = None;
        let index =
            ConnectorIndex::build(&missing_mate.connectors).expect("valid missing-mate index");
        let source = &missing_mate.connectors[index.by_port["rack.source.p0"].connector_index];
        let error = trace_physical_route_from_connector(&missing_mate, &index, &source.id, 0, 1)
            .expect_err("missing panel mate must fail");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MissingMateCable
        ));
    }

    #[test]
    fn rejects_wrong_breakout_lane_mapping() {
        let fabric = panel_route_fabric_with_connector_types(
            WiringPattern::Structured(WiringPatternStructured::Breakout {
                ratio: "1:4".to_string(),
            }),
            1,
            4,
            0,
            0,
            "Mpo8",
            "LcDuplex",
        );
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid breakout index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors).unwrap();
        let source_peer = ConnectorId::panel_face_at("rack.panel", 0, PanelSide::Front);
        let error = panel_cross_for_lane(&source_peer, 4, &panels, &index, None)
            .expect_err("fifth lane has no authored breakout mapping");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::InvalidLaneMapping { .. }
        ));
    }

    fn heterogeneous_breakout_route() -> FabricDef {
        panel_route_fabric_with_connector_types(
            WiringPattern::Structured(WiringPatternStructured::Breakout {
                ratio: "1:2".to_string(),
            }),
            1,
            2,
            0,
            0,
            "Mpo16",
            "Mpo8",
        )
    }

    fn only_panel_cross(route: &PhysicalRoute) -> &PhysicalRouteSegment {
        let crossings = route
            .segments
            .iter()
            .filter(|segment| segment.panel_cross_faces().is_some())
            .collect::<Vec<_>>();
        let [crossing] = crossings.as_slice() else {
            panic!("expected exactly one panel crossing: {route:?}");
        };
        crossing
    }

    #[test]
    fn heterogeneous_panel_cross_metadata_is_direction_independent() {
        let fabric = heterogeneous_breakout_route();
        let index = ConnectorIndex::build(&fabric.connectors).expect("index");
        let forward =
            trace_physical_route_from_connector(&fabric, &index, &fabric.connectors[0].id, 0, 1)
                .expect("forward trace");
        let reverse =
            trace_physical_route_from_connector(&fabric, &index, &fabric.connectors[3].id, 0, 1)
                .expect("reverse trace");
        let forward_cross = only_panel_cross(&forward);
        let reverse_cross = only_panel_cross(&reverse);
        assert_eq!(
            forward_cross.panel_cross_faces(),
            reverse_cross.panel_cross_faces(),
            "forward and reverse traces must expose one normalized crossing"
        );
        let (panel, front, back) = forward_cross.panel_cross_faces().unwrap();
        assert_eq!(panel, "rack.panel");
        assert_eq!(
            front,
            &PanelCrossFace {
                connector: ConnectorId::panel_face_at("rack.panel", 0, PanelSide::Front),
                position: 0,
                connector_type: "Mpo16".into(),
                position_capacity: 1,
                active_pairs: 8,
                lane_ordinal: 0,
            }
        );
        assert_eq!(
            back,
            &PanelCrossFace {
                connector: ConnectorId::panel_face_at("rack.panel", 0, PanelSide::Back),
                position: 0,
                connector_type: "Mpo8".into(),
                position_capacity: 2,
                active_pairs: 4,
                lane_ordinal: 0,
            }
        );
        // Directional traversal fields still record which side was entered.
        let PhysicalRouteSegment::PanelCross {
            connector_a: forward_a,
            ..
        } = forward_cross
        else {
            unreachable!()
        };
        let PhysicalRouteSegment::PanelCross {
            connector_a: reverse_a,
            ..
        } = reverse_cross
        else {
            unreachable!()
        };
        assert_eq!(forward_a, &front.connector);
        assert_eq!(reverse_a, &back.connector);
    }

    #[test]
    fn every_breakout_lane_crossing_normalizes_identically_in_both_directions() {
        let fabric = breakout_panel_faces("Mpo16", "Mpo8");
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid typed breakout index");
        let panels = PanelLookupIndex::build(&fabric.panels, &fabric.connectors)
            .expect("valid typed breakout panel");
        let def = |id: &ConnectorId| {
            fabric
                .connectors
                .iter()
                .find(|connector| &connector.id == id)
                .expect("indexed crossing connector")
        };
        let faces = |start: &ConnectorId, lane: u32| {
            let (crossed, crossed_lane, crossing) =
                panel_cross_for_lane(start, lane, &panels, &index, None).expect("crossing");
            let source = panel_cross_face(
                &crossing,
                crossing.source_side,
                crossing.source_position,
                def(start),
                lane,
                &index,
                None,
            )
            .expect("source face");
            let target = panel_cross_face(
                &crossing,
                crossing.source_side.opposite(),
                crossing.target_position,
                def(&crossed),
                crossed_lane,
                &index,
                None,
            )
            .expect("target face");
            match crossing.source_side {
                PanelSide::Front => (source, target),
                PanelSide::Back => (target, source),
            }
        };
        let front_id = ConnectorId::panel_face_at("rack.breakout", 0, PanelSide::Front);
        for lane in 0..8 {
            let forward = faces(&front_id, lane);
            let back_id = forward.1.connector.clone();
            let reverse = faces(&back_id, forward.1.lane_ordinal);
            assert_eq!(forward, reverse, "front lane {lane}");
            assert_eq!(
                (
                    forward.0.connector_type.as_str(),
                    forward.0.position_capacity
                ),
                ("Mpo16", 1)
            );
            assert_eq!(
                (
                    forward.1.connector_type.as_str(),
                    forward.1.position_capacity
                ),
                ("Mpo8", 2)
            );
            assert_eq!((forward.0.active_pairs, forward.1.active_pairs), (8, 4));
            assert_eq!(forward.0.lane_ordinal, lane);
            assert_eq!(
                (forward.1.position, forward.1.lane_ordinal),
                (lane / 4, lane % 4)
            );
        }
    }

    #[test]
    fn contradictory_or_swapped_panel_cross_profiles_fail_closed() {
        // The back face connector contradicts the declared back profile.
        let mut contradictory = heterogeneous_breakout_route();
        contradictory.panels[0].back_connector = Some("Mpo12".into());
        // The declaration's faces are swapped relative to the connectors.
        let mut swapped = heterogeneous_breakout_route();
        swapped.panels[0].front_connector = Some("Mpo8".into());
        swapped.panels[0].back_connector = Some("Mpo16".into());
        // A missing back declaration is not filled from the incoming side.
        let mut missing = heterogeneous_breakout_route();
        missing.panels[0].back_connector = None;
        for (label, fabric) in [
            ("contradictory", contradictory),
            ("swapped", swapped),
            ("missing", missing),
        ] {
            let index = ConnectorIndex::build(&fabric.connectors).expect("index");
            for start in [0, 3] {
                let error = trace_physical_route_from_connector(
                    &fabric,
                    &index,
                    &fabric.connectors[start].id,
                    0,
                    1,
                )
                .expect_err("contradictory panel-cross profile evidence must fail closed");
                assert!(
                    matches!(
                        error.reason,
                        PhysicalRouteFailure::PanelCrossProfileMismatch { .. }
                            | PhysicalRouteFailure::InvalidLaneMapping { .. }
                    ),
                    "{label} from connector {start}: {error:?}"
                );
            }
        }
    }

    #[test]
    fn panel_cross_carries_no_adjacent_cable_strand_count() {
        let source = include_str!("physical_routes.rs");
        let start = source
            .find("    PanelCross {\n        panel_id: String,")
            .expect("PanelCross variant");
        let end = start + source[start..].find("    },\n").expect("variant end");
        let variant = &source[start..end];
        assert!(
            !variant.contains("strand_count") && !variant.contains("connector_type"),
            "PanelCross must not carry scalar incoming-side metadata: {variant}"
        );
        assert!(
            variant.contains("front: PanelCrossFace") && variant.contains("back: PanelCrossFace")
        );
    }

    #[test]
    fn panel_cross_v1_is_read_and_any_other_format_is_rejected_with_the_common_message() {
        assert_eq!(PANEL_CROSS_FORMAT, "computwin.panel-cross/v1");
        require_panel_cross_format(PANEL_CROSS_FORMAT).unwrap();
        for found in [
            "computwin.panel-cross/v2",
            "computwin.panel-cross/v0",
            "racktwin.panel-cross/v1",
            "",
        ] {
            assert_eq!(
                require_panel_cross_format(found).unwrap_err().to_string(),
                format!(
                    "unsupported panel-cross format: found {found}, accepted {PANEL_CROSS_FORMAT}"
                )
            );
        }
    }

    #[test]
    fn rejects_ambiguous_authored_logical_endpoint() {
        let mut fabric = direct_fabric();
        fabric.connections.push(fabric.connections[0].clone());

        let error = validate_physical_routes(&fabric)
            .expect_err("one logical lane must not have multiple authored connections");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::AmbiguousLogicalEndpoint {
                ref port,
                peer_count: 2,
            } if port == "rack.source.p0"
        ));
    }

    #[test]
    fn ambiguous_endpoint_reports_first_port_in_order_with_exact_multiplicity() {
        let mut fabric = direct_fabric();
        let original = fabric.connections[0].clone();
        fabric.connections.push(original.clone());
        fabric.connections.push(original);
        let error = validate_physical_routes(&fabric)
            .expect_err("a three-way logical endpoint must be rejected");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::AmbiguousLogicalEndpoint {
                ref port,
                peer_count: 3,
            } if port == "rack.source.p0"
        ));
    }

    #[test]
    fn endpoint_degree_validation_uses_flat_sorted_records() {
        const SOURCE: &str = include_str!("physical_routes.rs");
        let start = SOURCE
            .find("fn validate_unambiguous_logical_endpoints(")
            .expect("endpoint validation");
        let end = SOURCE[start..]
            .find("pub fn diagnose_physical_route_for_connection(")
            .expect("next function");
        let body = &SOURCE[start..start + end];
        assert!(
            !body.contains(&["Vec<&", "ConnectionDef>>"].concat()),
            "endpoint degree must not allocate one vector per logical endpoint"
        );
    }

    #[test]
    fn rejects_typed_panel_cycle() {
        let panel_a = "rack.panel-a";
        let panel_b = "rack.panel-b";
        let a_front = ConnectorId::panel_face_at(panel_a, 0, PanelSide::Front);
        let a_back = ConnectorId::panel_face_at(panel_a, 0, PanelSide::Back);
        let b_front = ConnectorId::panel_face_at(panel_b, 0, PanelSide::Front);
        let b_back = ConnectorId::panel_face_at(panel_b, 0, PanelSide::Back);
        let mut fabric = FabricDef::default();
        fabric.panels = vec![
            panel(
                panel_a,
                1,
                1,
                Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
            ),
            panel(
                panel_b,
                1,
                1,
                Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
            ),
        ];
        fabric.connectors = vec![
            connector(a_front.clone(), None, Some("cycle-0")),
            connector(b_back, None, Some("cycle-0")),
            connector(b_front, None, Some("cycle-1")),
            connector(a_back, None, Some("cycle-1")),
        ];
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid cycle index");
        let error = trace_physical_route_from_connector(&fabric, &index, &a_front, 0, 1)
            .expect_err("typed panel cycle must fail");
        assert!(matches!(error.reason, PhysicalRouteFailure::Cycle));
    }

    #[test]
    fn materialized_only_validation_is_not_vacuous() {
        let mut fabric = direct_fabric();
        fabric.connections.clear();
        validate_physical_routes(&fabric)
            .expect("exact materialized connector facts are sufficient");

        fabric.connectors[1].bind_port = None;
        let error = validate_physical_routes(&fabric)
            .expect_err("incomplete materialized-only route must fail");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::UnboundTermination
        ));
    }

    #[test]
    fn connected_port_lookup_never_silently_drops_missing_physical_facts() {
        let mut missing_connector = direct_fabric();
        missing_connector.connectors[0].bind_port = None;
        let index =
            ConnectorIndex::build(&missing_connector.connectors).expect("valid connector index");
        let error = trace_physical_route_for_port(&missing_connector, &index, "rack.source.p0")
            .expect_err("an authored connection without a source connector must fail");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MissingSourceConnector { .. }
        ));

        let mut missing_mate = direct_fabric();
        for connector in &mut missing_mate.connectors {
            connector.mate_key = None;
        }
        let index = ConnectorIndex::build(&missing_mate.connectors).expect("valid connector index");
        let error = trace_physical_route_for_port(&missing_mate, &index, "rack.source.p0")
            .expect_err("an authored connection without a physical cable must fail");
        assert!(matches!(
            error.reason,
            PhysicalRouteFailure::MissingMateCable
        ));
    }
}

fn binary_map_route_error(
    connection: Option<&RouteContext<'_>>,
    detail: String,
) -> PhysicalRouteError {
    route_error(
        connection,
        None,
        None,
        None,
        PhysicalRouteFailure::ConnectorIndex { detail },
    )
}
