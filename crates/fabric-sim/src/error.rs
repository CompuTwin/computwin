//! Simulation error types.

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SimError {
    #[error("graph has no vertices")]
    EmptyGraph,

    #[error("vertex index {0} out of range (graph has {1} vertices)")]
    VertexOutOfRange(u32, u64),

    #[error("link table build failed: {0}")]
    LinkTableBuild(String),

    #[error("routing table build failed: {0}")]
    RoutingBuild(String),

    #[error("arena allocation failed: {0}")]
    ArenaAlloc(String),

    #[error("simulation not running")]
    NotRunning,

    #[error("simulation already running")]
    AlreadyRunning,

    #[error("vertex {vertex} is a {node_type} vertex, not a ComputeNic endpoint")]
    NotAnEndpoint { vertex: u32, node_type: String },

    #[error("graph has no ComputeNic endpoints")]
    NoEndpoints,

    #[error(
        "incast target {target} is in none of the graph's {domains} declared reachability domains"
    )]
    TargetOutsideReachabilityScope { target: u32, domains: usize },

    #[error(
        "incast target {target} has no sender: {} holds {members} ComputeNic endpoint(s)",
        match domain {
            Some(domain) => format!("reachability domain {domain}"),
            None => "the global reachability scope".to_string(),
        }
    )]
    NoSendersInDomain {
        target: u32,
        /// The declared domain index, or `None` under a global scope.
        domain: Option<u32>,
        members: usize,
    },

    #[error("invalid scenario {field}: {reason}")]
    InvalidScenario { field: &'static str, reason: String },

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, SimError>;
