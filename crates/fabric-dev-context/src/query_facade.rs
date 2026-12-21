//! Shared query-facade error types over native model snapshots.

use crate::{
    connections::ConnectionIndexError, contract::ContractError, pagination::PageError,
    projection::ProjectionError,
};

/// No successful query result or clipped catalog is published on failure.
#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// Admission bounds must be positive and representable.
    #[error("invalid native query limits")]
    InvalidLimits,
    /// Hierarchy selection covers rack inventory only, unlike exact owner selection.
    #[error("hierarchy_scope selects only device, panel, rack_equipment and rack; use owner_path for internal entities")]
    InvalidHierarchyKinds,
    /// A no-connect selection names terminals, which are internal ports only.
    #[error("no_connect selects only internal_port; leave kinds out or name internal_port")]
    InvalidNoConnectKinds,
    /// `properties` names what to return from `include_properties`; alone it selects nothing.
    #[error("properties limits include_properties; set include_properties to true to use it")]
    PropertiesWithoutInclude,
    /// The session handle or request identifies a different snapshot.
    #[error("query snapshot does not match the authorized handle")]
    SnapshotMismatch,
    /// Complete dependency records exceed their encoded catalog budget.
    #[error("captured dependency catalog exceeds its byte limit")]
    DependencyLimit,
    /// Distinct captured rows unexpectedly claim the same complete identity.
    #[error("duplicate captured dependency identity")]
    DuplicateDependency,
    /// Cooperative cancellation; actual native interruption belongs to the worker.
    #[error("native query cancelled")]
    Cancelled,
    /// Request/reply shape or cross-field semantics are invalid.
    #[error(transparent)]
    Contract(#[from] ContractError),
    /// Exact native membership, source evidence or freshness failed.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    /// Unknown subject or inconsistent native relation membership.
    #[error(transparent)]
    Connection(#[from] ConnectionIndexError),
    /// Catalog admission, signed paging or complete-envelope encoding failed.
    #[error(transparent)]
    Page(#[from] PageError),
    /// Native JSON projection could not be encoded.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
