//! Error types for fabric-graph operations.

use thiserror::Error;

/// Semantic stable-ID domain involved in a physical identity error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhysicalIdentityKind {
    Strand,
    Cable,
    Connector,
    Bundle,
    Vertex,
}

impl std::fmt::Display for PhysicalIdentityKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Strand => f.write_str("strand"),
            Self::Cable => f.write_str("cable"),
            Self::Connector => f.write_str("connector"),
            Self::Bundle => f.write_str("bundle"),
            Self::Vertex => f.write_str("vertex"),
        }
    }
}

/// Result type alias using GraphError.
pub type Result<T> = std::result::Result<T, GraphError>;

/// Errors that can occur during graph operations.
#[derive(Error, Debug)]
pub enum GraphError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid graph format: {0}")]
    InvalidFormat(String),

    #[error("Graph format v{format_version} is missing required {evidence} evidence")]
    MissingEvidence {
        evidence: &'static str,
        format_version: u32,
    },

    /// RT-ARCH-368: evidence present beside a graph whose format and lower
    /// witness do not bind it. It is rejected, never read silently.
    #[error(
        "Graph format v{format_version} does not bind {evidence} evidence to its lower witness; \
         the unbound {evidence} present beside this graph is rejected"
    )]
    UnboundEvidence {
        evidence: &'static str,
        format_version: u32,
    },

    #[error("Vertex not found: {0}")]
    VertexNotFound(String),

    #[error("Edge not found: {0}")]
    EdgeNotFound(String),

    #[error("Cable not found: {0}")]
    CableNotFound(String),

    #[error(
        "{kind} stable-ID collision at {id:016x}: canonical identities '{existing_name}' and '{conflicting_name}'"
    )]
    PhysicalIdentityCollision {
        kind: PhysicalIdentityKind,
        id: u64,
        existing_name: String,
        conflicting_name: String,
    },

    #[error("duplicate {kind} declaration for canonical identity '{name}'")]
    DuplicatePhysicalDeclaration {
        kind: PhysicalIdentityKind,
        name: String,
    },

    #[error("contradictory {kind} declaration for canonical identity '{name}': {details}")]
    ContradictoryPhysicalDeclaration {
        kind: PhysicalIdentityKind,
        name: String,
        details: String,
    },

    #[error(
        "{kind} canonical identity '{name}' derives to {expected:016x}, not persisted ID {actual:016x}"
    )]
    PhysicalIdentityMismatch {
        kind: PhysicalIdentityKind,
        name: String,
        expected: u64,
        actual: u64,
    },

    #[error(
        "edge ID {id:016x} is shared by row {first_row} ({first}) and row {second_row} ({second}): {}",
        if *.same_identity { "the same edge is declared twice" } else { "distinct edges share one ID" }
    )]
    DuplicateEdgeId {
        id: u64,
        first_row: u32,
        second_row: u32,
        first: String,
        second: String,
        same_identity: bool,
    },

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Builder error: {0}")]
    BuilderError(String),

    #[error("Index out of bounds: {index} >= {len}")]
    IndexOutOfBounds { index: usize, len: usize },

    #[error("Metadata error: {0}")]
    MetadataError(String),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Memory map error: {0}")]
    Mmap(String),
}
