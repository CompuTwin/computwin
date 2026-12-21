//! Consolidated integration tests (integration): one binary instead of 3.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod support;

mod persisted_event_identity;
mod run_contract_surfaces;
mod wrong_cable_ports;
