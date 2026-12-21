//! Consolidated integration tests (integration): one binary instead of 6.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod support;

mod artifact_set_manifest;
mod binary_cable_mapping_boundary;
mod cable_assembly_membership_schedule;
mod costed_bom_money;
mod faceplate_labels;
mod materialized_positive_corpus;
mod validated_bom;
