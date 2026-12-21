//! # fabric-analysis
//!
//! Analysis algorithms for datacenter fabric graphs.
//!
//! This crate provides:
//! - Reachability analysis (BFS/DFS with failure sets)
//! - Connectivity analysis (articulation points, cable bridges and cuts, k-connectivity)
//! - Path analysis (disjoint paths, hop counts)
//! - Failure simulation and impact analysis
//!
//! The algorithms use the following mechanisms to support larger graphs:
//! - Memory-efficient roaring bitmap representations
//! - Parallel execution via Rayon
//! - Support for failure sets to simulate outages
//!
//! Billion-edge behavior remains an unverified target pending a versioned
//! executable performance profile for each algorithm.

pub mod cable_cuts;
pub mod cable_reach;
pub mod check_summary;
pub mod component_index;
pub mod connectivity;
pub mod failure;
pub mod parallel;
pub mod path_summary;
pub mod pivot_rows;
pub mod reachability;
pub mod routing;
pub mod trace;
pub mod valley_free_summary;
pub mod weighted_paths;

pub use cable_cuts::{
    cable_bridges, cable_connectivity, CableBridge, CableBridgeKind, CableCut, CableCutError,
    CableGraph,
};
pub use component_index::{
    ComponentIndexError, ComponentOrdinal, ComponentSummary, StaticComponentIndex,
};
pub use connectivity::{
    articulation_points, is_k_vertex_connected, required_pair_losses, vertex_connectivity,
    LiveNeighbors, RequiredPairLoss, VertexConnectivity, VertexConnectivityError,
};
pub use failure::{
    CableFailureError, CriticalVertex, CriticalVertexReport, FailureImpact, FailureSimulator,
};
pub use parallel::{
    ApproximateAnalysis, ApproximateSelectionMethod, ApproximationCoverageSemantics,
    ApproximationError, ApproximationErrorSemantics, ApproximationProvenance, ParallelAnalysis,
};
pub use reachability::{
    bfs_reachable, bfs_reachable_excluding, exact_terminal_path_bound,
    exact_terminal_path_bound_with_stats, ExactTerminalPathBound, ReachabilityResult,
};
pub use routing::{LongestTerminalPath, RoutingError, RoutingPolicy, RoutingView, ShortestPaths};
pub use trace::{
    ports_under, rank_candidate_parts, rank_candidate_parts_first, rank_candidate_parts_sorted,
    trace_between, trace_between_explained, trace_between_paths, trace_between_vertex_ids,
    trace_between_with_routing, trace_from_hops, trace_shortest_path, FiberTrace,
    FiberTraceSegment, TraceConnector, TraceDiagnosis, TraceEndpoint, TraceError,
    TracePhysicalSegment, TraceVertex,
};
