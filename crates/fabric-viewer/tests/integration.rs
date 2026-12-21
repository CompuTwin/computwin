//! Consolidated integration tests (integration): one binary instead of 8.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod connector_index_validation;
mod loopback_boundary;
mod rack_cable_ownership;
mod rack_equipment;
mod simulation_api;
mod typed_device_roles;
mod verilog_cable_assemblies;
mod verilog_panels;
mod verilog_rack_cables;

mod hierarchy_navigation;
