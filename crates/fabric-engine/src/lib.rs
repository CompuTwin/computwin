//! Shared CompuTwin engine code used by the local CLI and embedded viewer.
//!
//! This crate contains native Verilog compilation, materialization and entity-detail helpers. It
//! deliberately stays local-first; production control-plane services live
//! outside the open-source core.
#![cfg_attr(
    not(feature = "graph-lowering"),
    doc = r#"
GraphIR lowering is an explicit native integration capability and is absent
from graph-independent/no-default builds:

```compile_fail
use fabric_engine::lower_fabric_to_graph;
```
"#
)]

#[cfg(feature = "verilog")]
pub mod build;
#[cfg(feature = "verilog")]
pub mod constraint_blocks;
#[cfg(feature = "verilog")]
pub mod model_inventory;
#[cfg(feature = "verilog")]
pub mod model_store;
#[cfg(feature = "verilog")]
pub mod normalize;
#[cfg(feature = "verilog")]
pub mod pathway_router;
#[cfg(feature = "verilog")]
pub mod scoped_detail;
#[cfg(feature = "verilog")]
pub mod scoped_records;
#[cfg(feature = "verilog")]
pub mod term_graph;
#[cfg(feature = "verilog")]
pub mod verilog;
#[cfg(feature = "verilog")]
pub mod verilog_bandwidth;
#[cfg(feature = "verilog")]
pub mod verilog_constraints;
#[cfg(feature = "verilog")]
pub mod verilog_diagnostics;
#[cfg(feature = "verilog")]
pub mod verilog_persistence;
#[cfg(feature = "verilog")]
mod verilog_placement_lookup;
#[cfg(feature = "verilog")]
mod verilog_rack_boundary;
#[cfg(feature = "verilog")]
mod verilog_rack_diagnostics;
#[cfg(feature = "verilog")]
pub mod verilog_resolution;
#[cfg(feature = "verilog")]
pub mod verilog_services;

/// Make the calling thread the only worker of this process's global rayon pool (RT-ARCH-827).
///
/// A process that must own no thread but its own (the native MCP worker samples a tracked
/// allocator and requires that no other thread is allocating) calls this first, before anything
/// can touch rayon. Every `par_iter`, `join`, `scope` and `install` in the engine then runs
/// inline on the calling thread and no pool thread is ever started. Jobs handed to the pool with
/// `rayon::spawn` are not picked up, so nothing the process runs may use `spawn`, `spawn_fifo` or
/// `spawn_broadcast`, and the calling thread must be the only one that calls into the engine.
/// Fails when the global pool already exists.
pub fn use_calling_thread_as_only_worker() -> anyhow::Result<()> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .use_current_thread()
        .build_global()
        .map_err(|e| anyhow::anyhow!("the global rayon pool already exists: {e}"))
}

pub mod detail;
#[cfg(feature = "graph-lowering")]
pub mod graph_lowering;
pub mod materialization;
/// RT-ARCH-119 source-bound NVL72 tray/ASIC/link incidence profiles.
pub mod nvlink_asic_incidence;
pub mod physical_routes;

#[cfg(feature = "graph-lowering")]
pub use graph_lowering::{graph_lowering_cardinality, GraphLoweringCardinality};
#[cfg(feature = "graph-lowering")]
pub use graph_lowering::{
    graph_lowerings_in_process, graph_lowerings_started, lower_fabric_to_graph,
    native_reachability_scope_contract,
};

pub mod placement_frame;
#[cfg(feature = "verilog")]
pub(crate) mod spec_memo;
#[cfg(feature = "verilog")]
pub mod verilog_containment;
#[cfg(feature = "verilog")]
pub(crate) mod verilog_internal;
#[cfg(feature = "verilog")]
mod verilog_latency;
#[cfg(feature = "verilog")]
pub mod verilog_link_requests;
#[cfg(feature = "verilog")]
mod verilog_nvlink;
#[cfg(feature = "verilog")]
mod verilog_optical;
#[cfg(feature = "verilog")]
mod verilog_origins;
#[cfg(feature = "verilog")]
mod verilog_panels;
#[cfg(feature = "verilog")]
pub mod verilog_pin_tables;
#[cfg(feature = "verilog")]
pub mod verilog_placement;
#[cfg(feature = "verilog")]
pub mod verilog_placement_choice;
#[cfg(feature = "verilog")]
pub mod verilog_power;
#[cfg(feature = "verilog")]
mod verilog_power_flow;
#[cfg(feature = "verilog")]
mod verilog_rack_equipment;
#[cfg(feature = "verilog")]
mod verilog_reference_designators;
#[cfg(feature = "verilog")]
pub mod verilog_route_choice;
#[cfg(feature = "verilog")]
pub mod verilog_scan_counts;

#[cfg(feature = "verilog")]
pub mod verilog_hops;

#[cfg(feature = "verilog")]
pub mod verilog_devices;

#[cfg(feature = "verilog")]
pub mod verilog_isolation;

#[cfg(feature = "verilog")]
pub mod verilog_wiring;

#[cfg(feature = "verilog")]
mod verilog_board;

#[cfg(feature = "verilog")]
pub mod verilog_plane_resilience;

#[cfg(feature = "verilog")]
mod verilog_lanes;

#[cfg(feature = "verilog")]
mod verilog_breakouts;

#[cfg(feature = "verilog")]
mod verilog_binary_cable_map;
#[cfg(feature = "verilog")]
mod verilog_cable_rows;
#[cfg(feature = "verilog")]
pub mod verilog_harness;

#[cfg(feature = "verilog")]
mod transceiver_comparison;
#[cfg(feature = "verilog")]
mod verilog_transceivers;

#[cfg(feature = "verilog")]
mod verilog_hierarchy_order;

#[cfg(feature = "verilog")]
pub mod verilog_fixed_routes;
