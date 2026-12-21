//! CompuTwin development-context contracts, captured inputs and service boundaries.
//!
//! Generated types represent payload shapes. They do not replace the full
//! schema, semantic, provenance, session, or freshness checks at API boundaries.

#[allow(clippy::all)]
pub mod generated;

pub mod caller_context;
pub mod connections;
pub mod contract;
mod contract_json;
mod contract_numbers;
mod contract_schema;
mod contract_semantics;
mod domains_reader;
pub mod entities;
mod file_uri;
pub mod identity_order;
pub mod input;
pub mod native;
pub mod pagination;
pub mod projection;
pub mod query_facade;
pub mod resolve;
pub mod resource_policy;
mod schema_registry;
pub mod service;
pub mod snapshot;
pub mod term_certificate;
mod term_export;
mod term_inspect;
pub mod term_machine;
mod term_relations;
pub mod term_session;
pub mod wire_json;

/// Transport-independent native target sessions.
pub mod target_session;
