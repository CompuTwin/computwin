//! Consolidated integration tests (integration): one binary instead of 4.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod cable_cuts;
mod endpoint_dead_ends;
mod failure;
mod failure_reachability_exactness;
mod failure_small_graph_oracle;
mod lost_members;
mod required_pair_losses;
mod routing_policy;
mod static_component_index;
mod untiered_forwarder_one_template;
mod valley_free_conductor;
