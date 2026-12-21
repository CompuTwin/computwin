//! Fixed-size packet representation for simulation.

use bytemuck::{Pod, Zeroable};

/// A 16-byte packet slot. `size == 0` means empty.
#[derive(Clone, Copy, Default, Pod, Zeroable)]
#[repr(C)]
pub struct PacketSlot {
    /// Originator vertex index
    pub src: u32,
    /// Destination vertex index
    pub dst: u32,
    /// Packet size in bytes (0 = empty slot)
    pub size: u16,
    /// QoS priority (0-7)
    pub priority: u8,
    /// Hop count (incremented per switch)
    pub hop_count: u8,
    /// Flow ID / sequence number
    pub payload: u32,
}

impl PacketSlot {
    /// Check if this slot is empty.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.size == 0
    }

    /// Create a new packet.
    #[inline]
    pub fn new(src: u32, dst: u32, size: u16, payload: u32) -> Self {
        Self {
            src,
            dst,
            size,
            priority: 0,
            hop_count: 0,
            payload,
        }
    }

    /// Clear this slot.
    #[inline]
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl std::fmt::Debug for PacketSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            write!(f, "PacketSlot(empty)")
        } else {
            write!(
                f,
                "PacketSlot(src={}, dst={}, size={}, hops={}, payload={})",
                self.src, self.dst, self.size, self.hop_count, self.payload
            )
        }
    }
}

// Compile-time size assertion
const _: () = assert!(std::mem::size_of::<PacketSlot>() == 16);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_packet_slot_size() {
        assert_eq!(std::mem::size_of::<PacketSlot>(), 16);
    }

    #[test]
    fn test_packet_slot_default_is_empty() {
        let slot = PacketSlot::default();
        assert!(slot.is_empty());
    }

    #[test]
    fn test_packet_slot_new() {
        let pkt = PacketSlot::new(10, 20, 1500, 42);
        assert!(!pkt.is_empty());
        assert_eq!(pkt.src, 10);
        assert_eq!(pkt.dst, 20);
        assert_eq!(pkt.size, 1500);
        assert_eq!(pkt.payload, 42);
        assert_eq!(pkt.hop_count, 0);
        assert_eq!(pkt.priority, 0);
    }

    #[test]
    fn test_packet_slot_clear() {
        let mut pkt = PacketSlot::new(10, 20, 1500, 42);
        pkt.clear();
        assert!(pkt.is_empty());
    }

    #[test]
    fn test_packet_slot_pod() {
        // Verify Pod/Zeroable by casting to bytes and back
        let pkt = PacketSlot::new(1, 2, 64, 99);
        let bytes: &[u8] = bytemuck::bytes_of(&pkt);
        assert_eq!(bytes.len(), 16);
        let pkt2: &PacketSlot = bytemuck::from_bytes(bytes);
        assert_eq!(pkt2.src, 1);
        assert_eq!(pkt2.dst, 2);
        assert_eq!(pkt2.size, 64);
        assert_eq!(pkt2.payload, 99);
    }
}
