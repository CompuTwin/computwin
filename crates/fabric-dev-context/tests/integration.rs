//! Consolidated integration tests (integration): one binary instead of 24.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod support;

mod bound_specification;
mod configured_numa;
mod connections;
mod contract_decoder;
mod contract_shapes;
mod freshness;
mod hierarchy_scope;
mod input_capture;
mod input_transfer;
mod logical_nvlink;
mod native_cpu_facts;
mod native_diagnostic_origins;
mod native_module_trays;
mod native_panels;
mod native_rack_equipment;
mod pagination;
mod projections;
mod queries;
mod query_facade;
mod resolution;
mod source_origins;
mod unknown_dimensions;
mod validation;
mod verilog_cm2_queries;
mod verilog_rack_paths;
mod verilog_system_model;
mod vocabulary_served;

mod target_session;
mod term_model;
