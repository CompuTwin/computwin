//! # fabric-sim
//!
//! Discrete-time network simulation with pluggable per-vertex state machines.
//!
//! Attaches a configurable state machine to every port in a `FabricGraph` for
//! packet-level simulation of queuing, routing, and congestion. Full named-2GW
//! packet simulation remains an unverified target pending a versioned
//! executable performance profile.
//!
//! ## Quick Start
//!
//! ```no_run
//! use std::sync::Arc;
//! use fabric_sim::prelude::*;
//!
//! // Load a graph (from fabric-graph)
//! let graph = Arc::new(fabric_graph::FabricGraph::open("my_topology.graph").unwrap());
//!
//! // Create simulation engine with unified state machine
//! let sm = UnifiedSm::new();
//! let mut engine = SimEngine::new(graph, sm, RoutingMode::FatTree).unwrap();
//!
//! // Configure an incast scenario
//! let scenario = IncastScenario { num_senders: 16, ..Default::default() };
//! let incast = scenario.configure(&mut engine).unwrap();
//! println!("{} senders to vertex {}", incast.senders.len(), incast.target);
//!
//! // Run for 100 ticks
//! engine.run(100);
//!
//! // Check stats
//! let stats = engine.stats();
//! println!("Tick {}: {} vertices simulated", engine.tick(), engine.num_vertices());
//! ```

pub mod arena;
pub mod engine;
pub mod error;
pub mod link;
pub mod machines;
pub mod packet;
pub mod routing;
pub mod run;
pub mod scenarios;
pub mod stats;
pub mod topology;
pub mod traits;
pub mod viewer;

/// Convenience prelude for common imports.
pub mod prelude {
    pub use crate::engine::{RoutingMode, SimEngine};
    pub use crate::error::{Result, SimError};
    pub use crate::link::{LinkTable, LogicalLink};
    pub use crate::machines::store_forward::{
        StoreForwardSwitch, SwitchPortConfig, SwitchPortState, SwitchPortStats,
    };
    pub use crate::machines::traffic_source::{
        SourceConfig, SourceState, SourceStats, TrafficSource,
    };
    pub use crate::machines::{UnifiedConfig, UnifiedSm, UnifiedState, UnifiedStats};
    pub use crate::packet::PacketSlot;
    pub use crate::routing::RoutingTable;
    pub use crate::scenarios::IncastScenario;
    pub use crate::stats::{HeatmapBuilder, StatsCollector};
    pub use crate::traits::PortStateMachine;
}

/// Staged internal-bus and fabric streaming simulation.
pub mod stream;
