//! Consolidated integration tests (integration_2): one binary instead of 6.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod common;

mod artifacts_validated_egress;
mod capture_tests;
mod compact_validate_output;
mod native_persisted_validation;
mod verilog_analysis;
mod verilog_service_resources;
