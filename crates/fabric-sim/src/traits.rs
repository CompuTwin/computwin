//! Core trait for pluggable per-vertex state machines.

use bytemuck::{Pod, Zeroable};

use crate::link::LogicalLink;
use crate::packet::PacketSlot;
use crate::routing::RoutingView;

/// Context provided to each state machine tick.
pub struct TickContext<'a> {
    /// Index of the vertex being ticked
    pub vertex_idx: u32,
    /// Current simulation tick
    pub tick: u64,
    /// Logical links for this vertex
    pub links: &'a [LogicalLink],
    /// Routing view for forwarding decisions
    pub routing: &'a RoutingView,
}

/// Trait for per-vertex state machines.
///
/// One SM instance per type (stateless strategy pattern). Per-vertex state
/// lives in the SimArena, not in the SM itself.
pub trait PortStateMachine: Send + Sync {
    /// Per-vertex mutable state
    type State: Copy + Pod + Zeroable + Default + Send + Sync;
    /// Per-vertex immutable configuration
    type Config: Copy + Pod + Zeroable + Default + Send + Sync;
    /// Per-vertex accumulated statistics
    type Stats: Copy + Pod + Zeroable + Default + Send + Sync;

    /// Execute one tick for a single vertex.
    ///
    /// - `state`: mutable per-vertex state
    /// - `config`: immutable per-vertex configuration
    /// - `stats`: mutable per-vertex statistics accumulator
    /// - `inbound`: packets arriving at this vertex (one per incoming link, from read buffer)
    /// - `outbound`: slots to write outgoing packets (one per outgoing link, into write buffer)
    /// - `ctx`: tick context with routing and link info
    fn tick(
        &self,
        state: &mut Self::State,
        config: &Self::Config,
        stats: &mut Self::Stats,
        inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        ctx: &TickContext<'_>,
    );

    /// Packets this vertex currently holds in its queues, for packet balance.
    fn queued(&self, _state: &Self::State, _config: &Self::Config) -> u32 {
        0
    }

    /// Name of this state machine type.
    fn name(&self) -> &'static str;
}
