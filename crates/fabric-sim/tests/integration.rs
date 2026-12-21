//! Consolidated integration tests (integration): one binary instead of 5.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod support;

mod aggregate_scope;
mod conservation;
mod incast_endpoint_receive;
mod incast_endpoints;
mod packet_routing;
mod simulation_statistics;
mod staged_stream;
mod switch_service;
mod verilog_service_streams;
