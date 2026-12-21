#![cfg(feature = "verilog")]

#[allow(dead_code)]
#[path = "support/nvl72_configured_asics.rs"]
mod nvl72_configured_asics;
#[allow(dead_code)]
#[path = "support/nvl_pod_analysis.rs"]
mod nvl_pod_analysis;

mod verilog_nvidia_gb200_source;
