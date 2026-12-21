//! Built-in state machines and the unified dispatch wrapper.

pub mod store_forward;
pub mod traffic_source;

use bytemuck::{Pod, Zeroable};

use crate::packet::PacketSlot;
use crate::routing::RoutingView;
use crate::stats::StatFields;
use crate::traits::{PortStateMachine, TickContext};

use store_forward::{StoreForwardSwitch, SwitchPortConfig, SwitchPortState, SwitchPortStats};
use traffic_source::{SourceConfig, SourceState, SourceStats, TrafficSource};

/// Tag values for UnifiedConfig dispatch.
pub const TAG_INACTIVE: u8 = 0;
pub const TAG_SWITCH: u8 = 1;
pub const TAG_SOURCE: u8 = 2;

/// Unified state — large enough to hold SwitchPortState (272 bytes).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct UnifiedState {
    pub bytes: [u8; 272],
}

// Safety: UnifiedState is #[repr(C)] and all bytes patterns are valid for u8.
unsafe impl Pod for UnifiedState {}
unsafe impl Zeroable for UnifiedState {}

impl Default for UnifiedState {
    fn default() -> Self {
        bytemuck::Zeroable::zeroed()
    }
}

/// Unified config — tag byte selects dispatch, data holds inner config.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct UnifiedConfig {
    /// 0=inactive, 1=switch, 2=source
    pub tag: u8,
    pub _pad: [u8; 7],
    /// Inner config data (large enough for either SwitchPortConfig or SourceConfig)
    pub data: [u8; 56],
}

// Safety: UnifiedConfig is #[repr(C)] and all byte patterns are valid for u8.
unsafe impl Pod for UnifiedConfig {}
unsafe impl Zeroable for UnifiedConfig {}

impl Default for UnifiedConfig {
    fn default() -> Self {
        bytemuck::Zeroable::zeroed()
    }
}

impl UnifiedConfig {
    /// Create a switch config.
    pub fn switch(config: SwitchPortConfig) -> Self {
        let mut uc = Self::default();
        uc.tag = TAG_SWITCH;
        let bytes = bytemuck::bytes_of(&config);
        uc.data[..bytes.len()].copy_from_slice(bytes);
        uc
    }

    /// Create a source config.
    pub fn source(config: SourceConfig) -> Self {
        let mut uc = Self::default();
        uc.tag = TAG_SOURCE;
        let bytes = bytemuck::bytes_of(&config);
        uc.data[..bytes.len()].copy_from_slice(bytes);
        uc
    }
}

/// Separate cumulative statistics for each built-in machine role.
///
/// Keeping both typed payloads prevents source generation/blocking from being
/// reinterpreted as switch forwarding/drops, including across role changes.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct UnifiedStats {
    switch: SwitchPortStats,
    source: SourceStats,
    /// Packets that arrived at a vertex that cannot accept them (inactive or
    /// source) and were discarded there.
    packets_blackholed: u32,
    _pad: u32,
}

impl UnifiedStats {
    pub(crate) fn set_switch_observations(&mut self, elapsed: u64) {
        self.switch.queue_observations = elapsed;
    }

    /// Read cumulative switch statistics (zero before any switch transition).
    pub fn as_switch_stats(&self) -> &SwitchPortStats {
        &self.switch
    }

    /// Read cumulative source statistics (zero before any source transition).
    pub fn as_source_stats(&self) -> &SourceStats {
        &self.source
    }
}

impl StatFields for UnifiedStats {
    fn packets_generated(&self) -> u64 {
        self.source.packets_generated as u64
    }

    fn packets_blocked(&self) -> u64 {
        self.source.packets_blocked as u64
    }

    fn packets_forwarded(&self) -> u64 {
        let switch_stats = self.as_switch_stats();
        switch_stats.packets_forwarded as u64
    }

    fn packets_delivered(&self) -> u64 {
        u64::from(self.switch.packets_delivered)
    }

    fn packets_blackholed(&self) -> u64 {
        u64::from(self.packets_blackholed)
    }

    fn packets_dropped(&self) -> u64 {
        let switch_stats = self.as_switch_stats();
        switch_stats.packets_dropped as u64
    }

    fn queue_depth_sum(&self) -> u64 {
        let switch_stats = self.as_switch_stats();
        switch_stats.queue_depth_sum
    }

    fn queue_observations(&self) -> u64 {
        self.as_switch_stats().queue_observations
    }

    fn max_queue_depth(&self) -> u32 {
        let switch_stats = self.as_switch_stats();
        switch_stats.max_queue_depth
    }
}

/// Unified state machine that dispatches based on config tag.
pub struct UnifiedSm {
    switch: StoreForwardSwitch,
    source: TrafficSource,
}

impl Default for UnifiedSm {
    fn default() -> Self {
        Self::new()
    }
}

impl UnifiedSm {
    pub fn new() -> Self {
        Self {
            switch: StoreForwardSwitch,
            source: TrafficSource,
        }
    }
}

impl UnifiedSm {
    fn blackhole(stats: &mut UnifiedStats, inbound: &[PacketSlot]) {
        let arrived = inbound.iter().filter(|pkt| !pkt.is_empty()).count() as u32;
        stats.packets_blackholed += arrived;
    }

    /// Run the built-in machine with local packet slots and a routing view.
    pub(crate) fn tick_flow(
        &self,
        state: &mut UnifiedState,
        config: &UnifiedConfig,
        stats: &mut UnifiedStats,
        inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        vertex: u32,
        _tick: u64,
        routing: &RoutingView,
    ) {
        match config.tag {
            TAG_SWITCH => {
                let inner_state: &mut SwitchPortState = bytemuck::from_bytes_mut(
                    &mut state.bytes[..std::mem::size_of::<SwitchPortState>()],
                );
                let inner_config: &SwitchPortConfig =
                    bytemuck::from_bytes(&config.data[..std::mem::size_of::<SwitchPortConfig>()]);
                let inner_stats = &mut stats.switch;
                self.switch.tick_routed(
                    inner_state,
                    inner_config,
                    inner_stats,
                    inbound,
                    outbound,
                    vertex,
                    routing,
                );
            }
            TAG_SOURCE => {
                let inner_state: &mut SourceState = bytemuck::from_bytes_mut(
                    &mut state.bytes[..std::mem::size_of::<SourceState>()],
                );
                let inner_config: &SourceConfig =
                    bytemuck::from_bytes(&config.data[..std::mem::size_of::<SourceConfig>()]);
                let inner_stats = &mut stats.source;
                self.source.tick_routed(
                    inner_state,
                    inner_config,
                    inner_stats,
                    outbound,
                    vertex,
                    routing,
                );
            }
            _ => {
                // Inactive: nothing is generated or forwarded; what arrives is
                // discarded and counted.
                Self::blackhole(stats, inbound);
            }
        }
        if config.tag == TAG_SOURCE {
            // A source never accepts inbound packets.
            Self::blackhole(stats, inbound);
        }
    }
}

impl PortStateMachine for UnifiedSm {
    type State = UnifiedState;
    type Config = UnifiedConfig;
    type Stats = UnifiedStats;

    fn tick(
        &self,
        state: &mut Self::State,
        config: &Self::Config,
        stats: &mut Self::Stats,
        inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        ctx: &TickContext<'_>,
    ) {
        self.tick_flow(
            state,
            config,
            stats,
            inbound,
            outbound,
            ctx.vertex_idx,
            ctx.tick,
            ctx.routing,
        );
    }

    fn queued(&self, state: &Self::State, config: &Self::Config) -> u32 {
        if config.tag == TAG_SWITCH {
            let inner: &SwitchPortState =
                bytemuck::from_bytes(&state.bytes[..std::mem::size_of::<SwitchPortState>()]);
            inner.queued()
        } else {
            0
        }
    }

    fn name(&self) -> &'static str {
        "unified"
    }
}

// Compile-time size assertions
const _: () = assert!(std::mem::size_of::<UnifiedState>() == 272);
const _: () = assert!(std::mem::size_of::<UnifiedConfig>() == 64);
const _: () = assert!(std::mem::size_of::<UnifiedStats>() == 48);

// Ensure inner types fit within unified containers
const _: () = assert!(std::mem::size_of::<SwitchPortState>() <= 272);
const _: () = assert!(std::mem::size_of::<SwitchPortConfig>() <= 56);
const _: () = assert!(std::mem::size_of::<SwitchPortStats>() == 32);
const _: () = assert!(std::mem::size_of::<SourceState>() <= 272);
const _: () = assert!(std::mem::size_of::<SourceConfig>() <= 56);
const _: () = assert!(std::mem::size_of::<SourceStats>() <= 16);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unified_config_switch() {
        let config = UnifiedConfig::switch(SwitchPortConfig {
            max_queue_depth: 16,
            _pad: 0,
        });
        assert_eq!(config.tag, TAG_SWITCH);
        let inner: &SwitchPortConfig =
            bytemuck::from_bytes(&config.data[..std::mem::size_of::<SwitchPortConfig>()]);
        assert_eq!(inner.max_queue_depth, 16);
    }

    #[test]
    fn test_unified_config_source() {
        let config = UnifiedConfig::source(SourceConfig {
            dst: 42,
            packet_size: 1500,
            send_interval: 1,
        });
        assert_eq!(config.tag, TAG_SOURCE);
        let inner: &SourceConfig =
            bytemuck::from_bytes(&config.data[..std::mem::size_of::<SourceConfig>()]);
        assert_eq!(inner.dst, 42);
        assert_eq!(inner.packet_size, 1500);
    }

    #[test]
    fn test_unified_stats_interpretation() {
        let mut stats = UnifiedStats::default();
        {
            let switch_stats = &mut stats.switch;
            switch_stats.packets_forwarded = 100;
            switch_stats.packets_dropped = 5;
        }
        assert_eq!(stats.packets_forwarded(), 100);
        assert_eq!(stats.packets_dropped(), 5);
    }
}
