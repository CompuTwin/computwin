//! # fabric-graph
//!
//! Core graph data structures and file format for datacenter fabric modeling.
//!
//! This crate provides:
//! - Stable vertex and edge identifiers
//! - Memory-mapped graph storage intended for large graphs; billion-edge
//!   operation remains an unverified target pending a versioned executable
//!   performance profile
//! - Streaming graph builder
//! - Efficient CSR (Compressed Sparse Row) representation
//! - Compositional binary cable-segment model:
//!   StrandEnd → Strand → Connector → Cable → Bundle
//!
//! ## Physical Fiber Model
//!
//! The supported binary cable-segment model is built from composition:
//!
//! ```text
//! StrandEnd - one terminus of a fiber (position in a connector)
//!     │
//! Strand - exactly two StrandEnds (the physical fiber, = graph edge)
//!     │
//! Connector - ordered set of StrandEnd slots (MPO-12 = positions 0-11)
//!     │
//! Cable - one binary segment with two Connectors, strands span between them
//!     │
//! Bundle - abstract grouping of Cables (conduit, pathway, etc.)
//! ```
//!
//! Within this contract, a Cable doesn't "contain" strands. A Cable is its two
//! connectors, and strands connect corresponding positions between them.
//! One-sided and true multi-ended assemblies require a separate typed assembly
//! model; they must not be approximated by weakening binary cable arity.
//!
//! ## Example
//!
//! ```no_run
//! use fabric_graph::{FabricGraph, CableId};
//!
//! let graph = FabricGraph::open("fabric.graph").unwrap();
//!
//! // Analyze a cable cut - get all affected strands, connectors, bundles
//! if let Some(physical) = graph.physical() {
//!     let impact = physical.analyze_cable_cut(CableId::from_name("rack1-spine1"));
//!     println!("Strands affected: {}", impact.unwrap().severed_strands.len());
//! }
//! ```

// GraphIR tables are little-endian, and the mmap readers view them as native
// integers without conversion (RT-ARCH-779). A big-endian host would misread
// every table, so refuse to build there instead of converting in some readers.
#[cfg(not(target_endian = "little"))]
compile_error!("fabric-graph reads little-endian GraphIR tables as native integers");

mod artifact_snapshot;
pub mod builder;
pub mod connector_profiles;
pub mod csr;
pub mod error;
pub mod format;
pub mod graph;
pub mod identity;
pub mod ids;
pub mod kinds;
pub mod physical;
pub mod physical_index;
pub mod reachability_scope;
pub mod scope_failure;
pub mod types;

// Core IDs
pub use ids::{EdgeId, VertexId};

// Physical model (new compositional design)
pub use connector_profiles::{
    write_connector_profile_evidence, ConnectorFaceProfileRef, ConnectorProfileEvidence,
    ConnectorProfileEvidenceRows, ConnectorProfileGeometry, ExactLaneRate,
    PackedConnectorFaceProfile, CONNECTOR_PROFILE_EVIDENCE_FILES,
};
pub use identity::{
    HierarchyKind, HierarchyKindDef, HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec,
    ReachabilityScopeView, SwitchTierAssignment, SwitchTierRef, SwitchTierRole,
    CURRENT_GRAPH_FORMAT_VERSION, SWITCH_TIER_EVIDENCE_FILES,
};
pub use kinds::{KIND_REGISTRY_FILE, KIND_REGISTRY_SCHEMA, MAX_KINDS_PER_AXIS};
pub use physical::{
    detect_polarity, Bundle, BundleFailureImpact, BundleId, BundleType, Cable, CableCutImpact,
    CableId, CableOrdinal, Connector, ConnectorFailureImpact, ConnectorId, ConnectorType,
    PolarityType, Strand, StrandEnd, StrandEndpoint, StrandFailureImpact, StrandId, StrandStatus,
    PHYSICAL_ID_DERIVATION_VERSION,
};
pub use physical_index::{PhysicalIndex, PhysicalIndexBuilder};
pub use reachability_scope::{
    DomainMembershipComparison, ReachabilityDomain, ReachabilityScopeContract,
};
pub use scope_failure::ScopeFailure;

// Graph types
pub use artifact_snapshot::{GraphArtifactFile, GraphArtifactSnapshot, GraphArtifactSnapshotEntry};
pub use builder::{
    graph_builders_created, EdgeSink, GraphBuilder, TopologyGenerator, TopologyMetadata,
};
pub use error::{GraphError, PhysicalIdentityKind, Result};
pub use format::{is_graph_format_entry, GRAPH_FORMAT_DIRECTORIES, GRAPH_FORMAT_FILES};
pub use graph::{
    graph_opens_in_process, opens_started, EdgeRef, FabricGraph, FailureSet, GraphColumns,
    HierarchyNodeRef, VertexRef,
};
pub use types::{
    EdgeAttrs, EdgeAttrsRef, EdgeRelation, EdgeRelationKind, EdgeRelationRef, NodeType, Tier,
    VertexAttrs, VertexKindDef, VertexKindFlags,
};
