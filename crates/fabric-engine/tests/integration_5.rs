//! Consolidated integration tests (integration_5): one binary instead of 9.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/facility_source_oracle.rs"]
mod facility_source_oracle;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/installed_optics.rs"]
mod installed_optics;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/nvl72_configured_asics.rs"]
mod nvl72_configured_asics;
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_port_directions.rs"]
mod source_port_directions;

mod materialization_ownership;
mod materialization_relocation;
mod verilog_bus_interfaces;
mod verilog_clos_source;
mod verilog_facility_constraints_public;
mod verilog_infiniband;
mod verilog_minimal_leaf_spine_reference;
mod verilog_nvidia_gb300_dgx_source;
mod verilog_topology_libraries;
