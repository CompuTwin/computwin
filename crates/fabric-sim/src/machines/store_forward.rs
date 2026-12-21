//! Store-and-forward switch state machine under the unit-capacity link model
//! (RT-ARCH-756, [`crate::stats::LinkModel::UnitCapacity`]).
//!
//! Each vertex has one shared 16-slot FIFO buffer (configurable depth,
//! tail-drop when full). Every tick it enqueues all inbound packets, then
//! scans the buffer once in FIFO order: each directed output link carries at
//! most one packet per tick, at most one packet addressed to this vertex is
//! delivered per tick, a packet with no route is dropped, and unsent packets
//! keep their order. Packet size and link rate do not affect timing.

use bytemuck::{Pod, Zeroable};

use crate::packet::PacketSlot;
use crate::routing::RoutingView;
use crate::traits::{PortStateMachine, TickContext};

/// Queue capacity (number of packet slots).
pub const QUEUE_CAPACITY: usize = 16;

/// Per-vertex state for a store-and-forward switch port.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct SwitchPortState {
    /// Ring buffer queue
    pub queue: [PacketSlot; QUEUE_CAPACITY],
    /// Head index (next to dequeue)
    pub head: u32,
    /// Tail index (next to enqueue)
    pub tail: u32,
    /// Current occupancy
    pub occupancy: u32,
    /// Padding to nice alignment
    pub _pad: u32,
}

impl Default for SwitchPortState {
    fn default() -> Self {
        bytemuck::Zeroable::zeroed()
    }
}

impl SwitchPortState {
    /// Try to enqueue a packet. Returns false if queue is full (tail-drop).
    /// `max_depth` is the configured maximum queue depth; 0 means use QUEUE_CAPACITY.
    #[inline]
    fn enqueue(&mut self, pkt: PacketSlot, max_depth: u32) -> bool {
        let effective_max = if max_depth == 0 {
            QUEUE_CAPACITY
        } else {
            (max_depth as usize).min(QUEUE_CAPACITY)
        };
        if self.occupancy as usize >= effective_max {
            return false;
        }
        self.queue[self.tail as usize % QUEUE_CAPACITY] = pkt;
        self.tail = (self.tail + 1) % QUEUE_CAPACITY as u32;
        self.occupancy += 1;
        true
    }

    /// Packets currently held in the queue.
    #[inline]
    pub fn queued(&self) -> u32 {
        self.occupancy
    }

    /// Try to dequeue a packet. Returns None if queue is empty. Service
    /// scans the FIFO directly; this is the queue model the unit tests pin.
    #[cfg(test)]
    fn dequeue(&mut self) -> Option<PacketSlot> {
        if self.occupancy == 0 {
            return None;
        }
        let pkt = self.queue[self.head as usize % QUEUE_CAPACITY];
        self.queue[self.head as usize % QUEUE_CAPACITY] = PacketSlot::default();
        self.head = (self.head + 1) % QUEUE_CAPACITY as u32;
        self.occupancy -= 1;
        Some(pkt)
    }
}

/// Per-vertex configuration for a switch port.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct SwitchPortConfig {
    /// Maximum queue depth (0 = use QUEUE_CAPACITY)
    pub max_queue_depth: u32,
    pub _pad: u32,
}

/// Per-vertex statistics for a switch port.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct SwitchPortStats {
    /// Sum of post-service occupancy across actual switch transitions.
    pub queue_depth_sum: u64,
    /// Number of post-service occupancy observations, including empty queues.
    pub queue_observations: u64,
    /// Packets sent on toward another vertex. Deliveries are not forwarding.
    pub packets_forwarded: u32,
    pub packets_dropped: u32,
    pub max_queue_depth: u32,
    /// Packets consumed here because this vertex is their destination.
    pub packets_delivered: u32,
}

/// Store-and-forward switch state machine.
pub struct StoreForwardSwitch;

impl StoreForwardSwitch {
    pub(super) fn tick_routed(
        &self,
        state: &mut SwitchPortState,
        config: &SwitchPortConfig,
        stats: &mut SwitchPortStats,
        inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        vertex: u32,
        routing: &RoutingView,
    ) {
        // 1. Enqueue all inbound packets
        for pkt in inbound {
            if !pkt.is_empty() {
                let mut pkt = *pkt;
                // TTL check: drop packets that have exceeded maximum hop count
                if pkt.hop_count >= 255 {
                    stats.packets_dropped += 1;
                    continue;
                }
                pkt.hop_count += 1;
                if !state.enqueue(pkt, config.max_queue_depth) {
                    stats.packets_dropped += 1;
                }
            }
        }

        // 2. Serve the buffer once in FIFO order: one packet per output link,
        //    one delivery per tick; unsent packets keep their order.
        let pending = state.occupancy;
        let mut kept = 0u32;
        let mut delivered = false;
        for i in 0..pending {
            let pkt = state.queue[((state.head + i) as usize) % QUEUE_CAPACITY];
            let keep = if pkt.dst == vertex {
                if delivered {
                    true
                } else {
                    // Arrived at its destination: delivered, not forwarded.
                    delivered = true;
                    stats.packets_delivered += 1;
                    false
                }
            } else {
                match routing.next_hop(vertex, pkt.dst, pkt.src) {
                    Some(link_idx) if (link_idx as usize) < outbound.len() => {
                        let slot = &mut outbound[link_idx as usize];
                        if slot.is_empty() {
                            *slot = pkt;
                            stats.packets_forwarded += 1;
                            false
                        } else {
                            // That link already carries a packet this tick.
                            true
                        }
                    }
                    // No route, or a link index out of bounds: drop and count.
                    _ => {
                        stats.packets_dropped += 1;
                        false
                    }
                }
            };
            if keep {
                state.queue[((state.head + kept) as usize) % QUEUE_CAPACITY] = pkt;
                kept += 1;
            }
        }
        for i in kept..pending {
            state.queue[((state.head + i) as usize) % QUEUE_CAPACITY] = PacketSlot::default();
        }
        state.occupancy = kept;
        state.tail = (state.head + kept) % QUEUE_CAPACITY as u32;
        if kept == 0 {
            state.head = 0;
            state.tail = 0;
        }

        // 3. Update queue depth stats
        stats.queue_depth_sum = stats
            .queue_depth_sum
            .checked_add(u64::from(state.occupancy))
            .expect("queue depth statistics overflow");
        stats.queue_observations = stats
            .queue_observations
            .checked_add(1)
            .expect("queue observation statistics overflow");
        stats.max_queue_depth = stats.max_queue_depth.max(state.occupancy);
    }
}

impl PortStateMachine for StoreForwardSwitch {
    type State = SwitchPortState;
    type Config = SwitchPortConfig;
    type Stats = SwitchPortStats;

    fn tick(
        &self,
        state: &mut Self::State,
        config: &Self::Config,
        stats: &mut Self::Stats,
        inbound: &[PacketSlot],
        outbound: &mut [PacketSlot],
        ctx: &TickContext<'_>,
    ) {
        self.tick_routed(
            state,
            config,
            stats,
            inbound,
            outbound,
            ctx.vertex_idx,
            ctx.routing,
        );
    }

    fn name(&self) -> &'static str {
        "store_forward_switch"
    }
}

// Size assertion: SwitchPortState = 16 packets * 16B + 4 * 4B = 272B
const _: () = assert!(std::mem::size_of::<SwitchPortState>() == 272);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_switch_port_state_size() {
        assert_eq!(std::mem::size_of::<SwitchPortState>(), 272);
    }

    #[test]
    fn test_enqueue_dequeue() {
        let mut state = SwitchPortState::default();
        let pkt = PacketSlot::new(1, 2, 64, 42);

        assert!(state.enqueue(pkt, 0));
        assert_eq!(state.occupancy, 1);

        let out = state.dequeue().unwrap();
        assert_eq!(out.src, 1);
        assert_eq!(out.dst, 2);
        assert_eq!(state.occupancy, 0);
    }

    #[test]
    fn test_queue_full_tail_drop() {
        let mut state = SwitchPortState::default();
        for i in 0..QUEUE_CAPACITY {
            assert!(state.enqueue(PacketSlot::new(i as u32, 0, 64, 0), 0));
        }
        // Queue full — should tail-drop
        assert!(!state.enqueue(PacketSlot::new(99, 0, 64, 0), 0));
        assert_eq!(state.occupancy as usize, QUEUE_CAPACITY);
    }

    #[test]
    fn test_queue_empty_dequeue() {
        let mut state = SwitchPortState::default();
        assert!(state.dequeue().is_none());
    }

    #[test]
    fn test_queue_wrap_around() {
        let mut state = SwitchPortState::default();
        // Fill and drain multiple times to test wrap-around
        for round in 0..3u32 {
            for i in 0..QUEUE_CAPACITY {
                assert!(state.enqueue(PacketSlot::new(round * 100 + i as u32, 0, 64, 0), 0));
            }
            for i in 0..QUEUE_CAPACITY {
                let pkt = state.dequeue().unwrap();
                assert_eq!(pkt.src, round * 100 + i as u32);
            }
            assert_eq!(state.occupancy, 0);
        }
    }
}
