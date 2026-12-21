//! Consolidated integration tests (integration_4): one binary instead of 11.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod common;

mod artifact_set_cli;
mod fabric_n1_cli;
mod validation_report_output;
mod verilog_azure_ai_source;
mod verilog_hardware_reference;
mod verilog_infiniband;
mod verilog_lane_diversity_source;
mod verilog_meta_dsf_structure;
mod verilog_meta_f16;
mod verilog_nvl72_greenfield;
mod verilog_panel_harness_cut;

/// Read the independently verified flat view of the sealed term output.
#[path = "support/fresh_model.rs"]
mod fresh_model;

fn sealed_term_fabric(dir: &std::path::Path) -> (String, serde_json::Value) {
    let (seal, stored) = fresh_model::load(dir);
    let fabric = stored.flat_view().unwrap().fabric;
    (seal.model_id, serde_json::to_value(fabric).unwrap())
}
