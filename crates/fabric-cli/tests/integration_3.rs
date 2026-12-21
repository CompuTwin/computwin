//! Consolidated integration tests (integration_3): one binary instead of 7.
//! Each former test file is a module, so test names are `<file>::<test>`.

#[allow(dead_code)] // shared helpers: each file uses a subset
mod common;

mod cutsheet_import_options;
mod diff_cli;
mod drift_timeline_scenarios;
mod native_authority_policy;
mod netbox_gather_cli;
mod reconcile_plan_receipts;
mod verilog_intent_negatives;
mod verilog_nvidia_gb300_dgx_source;
mod verilog_rack_diagnostics;

#[cfg(unix)]
#[test]
fn inventory_plugin_kit() {
    let status = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/import_kit.py"))
        .arg(env!("CARGO_BIN_EXE_computwin"))
        .status()
        .unwrap();
    assert!(status.success());
}
