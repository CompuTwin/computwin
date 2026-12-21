//! Consolidated integration tests (integration_2): one binary instead of 4.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/component_bindings.rs"]
mod component_bindings;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/installed_optics.rs"]
mod installed_optics;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/nvl72_configured_asics.rs"]
mod nvl72_configured_asics;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_port_directions.rs"]
mod source_port_directions;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_rack_placements.rs"]
mod source_rack_placements;

mod verilog_canonical_nvl72;
mod verilog_nvlink_ownership;
mod verilog_port_assignment;
