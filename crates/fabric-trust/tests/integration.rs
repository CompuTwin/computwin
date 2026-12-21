//! Consolidated integration tests (integration): one binary instead of 22.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod architecture_boundary;
mod binary_cable_position_maps;
mod cable_assembly_membership_admission;
mod fabric_def_production;
mod internal_link_length;
mod lower_scale_architecture;
mod lower_validation;
mod materialized_admission_boundary;
mod materialized_bom_catalog_refinement;
mod materialized_conflict_facts;
mod materialized_panel_projection;
mod materialized_rack_bundle_refinement;
mod materialized_transceiver_facility_refinement;
mod materialized_validation;
mod missing_switch_tier_authority;
mod native_inventory_refinement;
mod physical_context;
mod physical_row_scope_root;
mod root_validation;
mod source_origins;
mod tcb_closure;
mod topology_scope_digest;
mod trunk_group_projection;
mod unknown_cable_length;
