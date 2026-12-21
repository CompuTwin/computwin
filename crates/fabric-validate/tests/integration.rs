//! Consolidated integration tests (integration): one binary instead of 11.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod check_registry;
mod compact_report_metadata;
mod domain_rows;
mod endpoint_scope;
mod fabric_only_n_minus_1_oracle;
mod fabric_only_one_template;
mod fabric_only_small_graph_oracle;
mod generic_tier_uniform_degree;
mod global_fabric_reachability;
mod n_minus_1_domains;
mod n_minus_1_small_graph_oracle;
mod prepared_component_validation;
mod reachability_domain_fallback;
mod report_wire_contract;
