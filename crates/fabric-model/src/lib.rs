//! # fabric-model
//!
//! Shared native model types: `FabricDef` and its parts, physical and
//! facility specs, connector and cable geometry, rack identity, internal
//! topology and the in-memory materialized view.
//!
//! This crate has no YAML or Starlark dependency. Format readers live in the
//! crates that own the format; this crate holds only the data model and its
//! validators.

pub mod affine;
#[cfg(test)]
mod alloc_count;
pub mod authored_connectors;
pub mod binary_cable_map;
pub mod breakout;
pub mod cable_assembly;
pub mod cable_geometry;
pub mod cable_naming;
pub mod cable_reach;
pub mod canonical_json;
pub mod check_words;
pub mod codec;
pub mod components;
pub mod conductors;
pub mod connector_geometry;
pub mod connector_id;
pub mod device_geometry;
pub mod disclosures;
pub mod domain_words;
pub mod electrical_contacts;
pub mod error;
pub mod face_geometry;
pub mod faceplate_numbering;
pub mod family;
pub mod field_mapping;
pub mod fixed_routes;
pub mod format_id;
pub mod identifier_escape;
pub mod internal_graph;
pub mod internal_topology;
pub mod isolation;
/// RT-ARCH-818 latency bound results of a reachability domain.
pub mod latency;
pub mod length;
pub mod materialized;
pub mod money;
pub mod normalized;
pub mod numeric;
pub mod nvlink_projection;
pub mod omissions;
/// RT-ARCH-817 optical loss budget results, the constraint mode and the loss source rule.
pub mod optical;
pub mod panel_geometry;
pub mod path_order;
pub mod physical;
pub mod physical_context;
pub mod pipeline;
pub mod polarity;
pub mod power;
pub mod rack_equipment;
/// RT-ARCH-091 rack physical-geometry authority and its one versioned diagnostic default.
pub mod rack_geometry;
/// RT-ARCH-087 typed, namespaced rack identity and its versioned encoding.
pub mod rack_identity;
pub mod rack_ownership;
pub(crate) mod scan_visits;
pub mod schema;
pub mod serial_order;
pub mod source_origins;
pub mod stage_timing;
pub mod stand_ins;
pub mod tier_error;
pub mod topology_scope;
pub mod types;
pub mod variants;

pub use connector_geometry::{ConnectorType, UnknownConnectorType};
pub use error::{DslError, Result};
pub use family::FabricFamily;
pub use field_mapping::{FieldMapping, CANONICAL_FIELDS};
pub use fixed_routes::CableRouteAssignment;
pub use length::{Length, LengthUnit};
pub use materialized::{
    materialized_cable_length_m, unknown_length_cable_ids, unknown_length_cables,
    validate_materialized_cable_class_weight_projection,
    validate_materialized_cable_length_projection, validate_materialized_connector_position_labels,
    MaterializeDefaults, MaterializedView, MvBundle, MvCableRoute, MvConstraintAnchor,
    MvConstraintResult, MvDevice, MvFacility, MvPatchPanel, MvPathway, MvPowerDomain, MvRack,
    MvRouteStatus, MvTransceiver, MvTrunkGroup, MvWeightSource,
};
pub use panel_geometry::{PanelGeometry, PanelRowLayout};
pub use physical::{
    CableClassSpec, CableWeightOverrideSpec, FacilityBounds, FacilityImport, FacilityObstacle,
    FacilityObstacleKind, FacilityRoom, FacilityShape, FacilitySpec, Pathway, PathwaySegment,
    PowerDomainSpec, RouteObjective, RoutePolicySpec, SplitPolicy, TrunkWeightOverrideSpec,
};
pub use physical_context::{PhysicalContext, RackPairTrunkWeight};
pub use pipeline::{Provenance, Unverified};
pub use rack_equipment::{RackEquipmentDef, RackEquipmentRole, TrayPosition};
pub use schema::{
    DevicePhysicalSpec, PanelPhysicalSpec, PhysicalTemplates, RackPhysicalSpec, WiringDomain,
};
pub use tier_error::TierError;
pub use types::{
    validate_port_capacity_partitions, validate_rack_elevation_absences, BundleDef, BundleTypeDef,
    CableMedium, ComponentRef, ComputeDef, ConductorEnds, ConnectionDef, ConnectorDef,
    DeviceHardwareFacts, FabricDef, FabricDefFormat, FabricDefFormatError, GraphHierarchyIndex,
    GraphHierarchyNodeDef, GroupDef, HardwareFactSource, LocationDef, MateScopeEvidence,
    MateScopeIndex, OmittedPart, PartSpec, PatchPanelDef, PatchPanelInstanceWitness, PolarityType,
    PortCapacityPartition, PortCapacitySlice, PortDef, PortDirection, PositionDef, RackDef,
    RackElevationAbsence, RackEnvelopeMm, RackPlacement, StandInFact, SwitchDef, SwitchTierDef,
    SwitchTierRole, TransceiverDef, RACK_ELEVATION_ABSENCE_FORMAT_V1,
};

pub mod source;

pub mod cutsheet;
pub mod cutsheet_panels;
pub use cutsheet::{
    parse_cutsheet, parse_cutsheet_with_panel_contract, CutSheetDispositionReport, CutSheetOptions,
    DecommissionedRowPolicy, DeviceRule, DeviceRuleRole, PlannedRowPolicy,
};
pub use cutsheet_panels::{CutSheetPanelBinding, CutSheetPanelContract};
