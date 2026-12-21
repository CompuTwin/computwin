//! Consolidated integration tests (integration): one binary instead of 8.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod common;

mod cable_routing_integration_test;
mod materialized_position_presence;
mod materialized_rack_position_absence;
mod module_trays;
mod panel_face_projection;
mod physical_row_scope_routing;
mod rack_connector_ownership;
mod rack_equipment;
mod unplaced_racks;

mod riscv_hall_floor;
