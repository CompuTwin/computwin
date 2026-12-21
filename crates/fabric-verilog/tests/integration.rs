//! Consolidated integration tests (integration): one binary instead of 24.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod aspect_keys;
mod assembly_parts;
mod binary_cable_position_map;
mod block_tree_differential;
mod constraint_bandwidth;
mod constraint_block_buses;
mod constraint_blocks;
mod constraint_diagnostics;
mod constraint_inventory_equivalence;
mod constraint_network_domains;
mod constraint_pattern_law;
mod constraint_physical_routes;
mod constraint_root_queries;
mod constraint_sets_tcl;
mod constraints;
mod corpus_checks;
mod endpoint_tiers;
mod frontend;
mod generation_lock_admission;
mod hyperscale_routing;
mod installed_transceivers;
mod libraries;
mod logical_plane_ordinals;
mod module_trays;
mod native_frontend_differential;
mod nvidia_specifications;
mod part_model;
mod physical_context;
mod pinout_contradictions;
mod port_capacity_partitions;
mod portable_design;
mod rack_equipment;
mod service_resources;
mod topology_scopes;
