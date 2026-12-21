//! Consolidated integration tests (integration_1): one binary instead of 8.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;

mod cable_assembly_membership_cut;
mod cutsheet_panel_routes;
mod physical_route_authority_boundary;
mod physical_route_diagnostics_determinism;
mod verilog_link_requests;
mod verilog_nvl72_greenfield;
mod verilog_pool_validators;
