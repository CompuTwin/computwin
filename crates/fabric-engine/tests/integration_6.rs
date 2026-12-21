//! Consolidated integration tests (integration_6): one binary instead of 18.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[cfg(feature = "verilog")]
#[path = "support/riscv_datacenter.rs"]
mod riscv_datacenter_support;

#[cfg(feature = "verilog")]
#[allow(dead_code)]
#[path = "support/datacenter_project.rs"]
mod datacenter_project_support;

#[cfg(feature = "verilog")]
#[cfg(feature = "verilog")]
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/installed_optics.rs"]
mod installed_optics;
#[cfg(feature = "verilog")]
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/nvl72_configured_asics.rs"]
mod nvl72_configured_asics;
#[cfg(feature = "verilog")]
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/meta_dsf_source_oracle.rs"]
mod source_oracle;
#[cfg(feature = "verilog")]
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_port_directions.rs"]
mod source_port_directions;
#[cfg(feature = "verilog")]
#[allow(dead_code)] // shared helpers: each file uses a subset
#[path = "support/source_rack_placements.rs"]
mod source_rack_placements;

mod verilog_a100_brownfield;
mod verilog_authored_copper;
mod verilog_aws_efa_inspired;
mod verilog_azure_ai_source;
mod verilog_connector_catalog;
mod verilog_datacenter_project;
mod verilog_fat_tree_source;
mod verilog_gate_host_budgets;
mod verilog_gb200_nvl72_pod_source;
mod verilog_hierarchy_order;
mod verilog_internal_graph;
mod verilog_internal_relations;
mod verilog_meta_dsf_structure;
mod verilog_mixed_height;
mod verilog_nvlink_tier_authority;
mod verilog_onboarding_ai_cluster;
mod verilog_ownership_endpoints;
mod verilog_part_forwarding;
mod verilog_pin_tables;
mod verilog_placement_choice;
mod verilog_power_flow;
mod verilog_power_links;
mod verilog_reference_designators;
mod verilog_showcase_dragonfly_scopes;
mod verilog_structured_leaf_spine_source;
mod verilog_switch_tier;
mod verilog_terminal_domains;
mod verilog_terminal_ends;

mod riscv_datacenter;

mod riscv_hall;
