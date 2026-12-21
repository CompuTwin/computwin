//! Content-addressed drift timeline ("git for topology").
//!
//! Spec: Topology Drift Timeline — Design Spec (removed 2026-11-22; `git show 49d5f9d0:docs/superpowers/specs/2026-05-17-topology-drift-timeline-design.md`)
//! The spec predates the JSON index: index rows are `change-v1` and
//! `observed`, and expected deltas are structural-delta-v1 blobs (RT-ARCH-762).

pub mod canonical;
pub mod change;
pub mod store;

pub use canonical::CanonKind;
pub use change::{Change, ObservedCommit, TimelineRef};
pub use store::TimelineStore;
