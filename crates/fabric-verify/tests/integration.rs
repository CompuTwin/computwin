//! Consolidated integration tests (integration): one binary instead of 4.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod check_registry;
mod check_summary_roundtrip;
mod copper_route_lengths;
mod dependency_boundary;
mod design_validation;
mod machine_validation_scope;
mod placement_coverage;
mod route_formulas_share_one_traversal;
