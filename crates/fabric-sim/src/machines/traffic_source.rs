//! Traffic source state machine — generates packets from compute NICs.

use bytemuck::{Pod, Zeroable};

use crate::packet::PacketSlot;
use crate::routing::RoutingView;
use crate::traits::{PortStateMachine, TickContext};

/// Per-vertex state for a traffic source.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct SourceState {
    /// Next sequence number
    pub seq: u32,
    /// Countdown timer (ticks until next send)
    pub countdown: u32,
}

/// Per-vertex configuration for a traffic source.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct SourceConfig {
    /// Destination vertex index, including valid vertex zero
    pub dst: u32,
    /// Packet size in bytes
    pub packet_size: u16,
    /// Send interval in ticks (0 = inactive)
    pub send_interval: u16,
}

/// Per-vertex statistics for a traffic source.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct SourceStats {
    pub packets_generated: u32,
    pub packets_blocked: u32,
}

/// Traffic source state machine.
pub struct TrafficSource;

impl TrafficSource {
    pub(super) fn tick_routed(
        &self,
        state: &mut SourceState,
        config: &SourceConfig,
        stats: &mut SourceStats,
        outbound: &mut [PacketSlot],
        vertex: u32,
        routing: &RoutingView,
    ) {
        // A zero send interval disables generation without reserving a vertex index.
        if config.send_interval == 0 {
            return;
        }

        // Decrement countdown
        if state.countdown > 0 {
            state.countdown -= 1;
            return;
        }

        // Time to send
        state.countdown = config.send_interval as u32 - 1;

        // A zero-size slot is the engine's empty marker: such a "packet" would
        // vanish uncounted, so the attempt is blocked instead (RT-ARCH-756).
        if config.packet_size == 0 {
            stats.packets_blocked += 1;
            return;
        }

        // Find the outbound link via routing
        let link_idx = routing.next_hop(vertex, config.dst, vertex);

        if let Some(li) = link_idx {
            let li = li as usize;
            if li < outbound.len() && outbound[li].is_empty() {
                outbound[li] = PacketSlot::new(vertex, config.dst, config.packet_size, state.seq);
                state.seq += 1;
                stats.packets_generated += 1;
            } else {
                stats.packets_blocked += 1;
            }
        } else {
            stats.packets_blocked += 1;
        }
    }
}

impl PortStateMachine for TrafficSource {
    type State = SourceState;
    type Config = SourceConfig;
    type Stats = SourceStats;

    fn tick(
        &self,
        state: &mut Self::State,
        config: &Self::Config,
        stats: &mut Self::Stats,
        _inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        ctx: &TickContext<'_>,
    ) {
        self.tick_routed(state, config, stats, outbound, ctx.vertex_idx, ctx.routing);
    }

    fn name(&self) -> &'static str {
        "traffic_source"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_source_config_size() {
        assert_eq!(std::mem::size_of::<SourceConfig>(), 8);
    }

    #[test]
    fn test_source_state_size() {
        assert_eq!(std::mem::size_of::<SourceState>(), 8);
    }

    #[test]
    fn test_source_stats_size() {
        assert_eq!(std::mem::size_of::<SourceStats>(), 8);
    }

    #[test]
    fn test_source_default_config_inactive() {
        let config = SourceConfig::default();
        assert_eq!(config.send_interval, 0, "default config should be inactive");
        assert_eq!(config.dst, 0);
        assert_eq!(config.packet_size, 0);
    }
}
