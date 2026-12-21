//! Consolidated integration tests (integration_1): one binary instead of 6.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod common;

mod failure_cli_semantics;
mod info_typed_breakdown;
mod native_checked_certificate;
mod route_harness_cli;
mod validate_checks_filter;
mod verilog_aggregate_diagnostics;
mod verilog_facility_evolution;
mod viewer_loopback_help;
