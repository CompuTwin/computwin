//! SimArena — flat anonymous mmap with double-buffered packet slots.
//!
//! Layout:
//! ```text
//! [State; num_vertices] [Config; num_vertices] [Stats; num_vertices]
//! [PacketSlot; total_links] (buffer A)  [PacketSlot; total_links] (buffer B)
//! ```
//!
//! Even ticks read A/write B; odd ticks read B/write A.

use std::ptr;

use bytemuck::{Pod, Zeroable};
use memmap2::MmapMut;

use crate::error::{Result, SimError};
use crate::packet::PacketSlot;

/// Anonymous mmap arena for simulation state.
pub struct SimArena<S, C, T>
where
    S: Copy + Pod + Zeroable + Default,
    C: Copy + Pod + Zeroable + Default,
    T: Copy + Pod + Zeroable + Default,
{
    mmap: MmapMut,
    num_vertices: usize,
    total_links: usize,
    state_offset: usize,
    config_offset: usize,
    stats_offset: usize,
    buf_a_offset: usize,
    buf_b_offset: usize,
    _marker: std::marker::PhantomData<(S, C, T)>,
}

impl<S, C, T> SimArena<S, C, T>
where
    S: Copy + Pod + Zeroable + Default,
    C: Copy + Pod + Zeroable + Default,
    T: Copy + Pod + Zeroable + Default,
{
    /// Allocate a new arena for the given vertex and link counts.
    pub fn new(num_vertices: usize, total_links: usize) -> Result<Self> {
        let state_size = num_vertices * std::mem::size_of::<S>();
        let config_size = num_vertices * std::mem::size_of::<C>();
        let stats_size = num_vertices * std::mem::size_of::<T>();
        let buf_size = total_links * std::mem::size_of::<PacketSlot>();

        let state_offset = 0;
        let config_offset = state_offset + state_size;
        let stats_offset = config_offset + config_size;
        let buf_a_offset = stats_offset + stats_size;
        let buf_b_offset = buf_a_offset + buf_size;
        let total = buf_b_offset + buf_size;

        if total == 0 {
            // Empty arena for zero-vertex graphs
            return Ok(Self {
                mmap: MmapMut::map_anon(1).map_err(|e| SimError::ArenaAlloc(e.to_string()))?,
                num_vertices,
                total_links,
                state_offset,
                config_offset,
                stats_offset,
                buf_a_offset,
                buf_b_offset,
                _marker: std::marker::PhantomData,
            });
        }

        let mmap = MmapMut::map_anon(total).map_err(|e| SimError::ArenaAlloc(e.to_string()))?;

        Ok(Self {
            mmap,
            num_vertices,
            total_links,
            state_offset,
            config_offset,
            stats_offset,
            buf_a_offset,
            buf_b_offset,
            _marker: std::marker::PhantomData,
        })
    }

    /// Get mutable slice of per-vertex states.
    pub fn states_mut(&mut self) -> &mut [S] {
        if self.num_vertices == 0 {
            return &mut [];
        }
        let start = self.state_offset;
        let end = start + self.num_vertices * std::mem::size_of::<S>();
        bytemuck::cast_slice_mut(&mut self.mmap[start..end])
    }

    /// Get slice of per-vertex states.
    pub fn states(&self) -> &[S] {
        if self.num_vertices == 0 {
            return &[];
        }
        let start = self.state_offset;
        let end = start + self.num_vertices * std::mem::size_of::<S>();
        bytemuck::cast_slice(&self.mmap[start..end])
    }

    /// Get mutable slice of per-vertex configs.
    pub fn configs_mut(&mut self) -> &mut [C] {
        if self.num_vertices == 0 {
            return &mut [];
        }
        let start = self.config_offset;
        let end = start + self.num_vertices * std::mem::size_of::<C>();
        bytemuck::cast_slice_mut(&mut self.mmap[start..end])
    }

    /// Get slice of per-vertex configs.
    pub fn configs(&self) -> &[C] {
        if self.num_vertices == 0 {
            return &[];
        }
        let start = self.config_offset;
        let end = start + self.num_vertices * std::mem::size_of::<C>();
        bytemuck::cast_slice(&self.mmap[start..end])
    }

    /// Get mutable slice of per-vertex stats.
    pub fn stats_mut(&mut self) -> &mut [T] {
        if self.num_vertices == 0 {
            return &mut [];
        }
        let start = self.stats_offset;
        let end = start + self.num_vertices * std::mem::size_of::<T>();
        bytemuck::cast_slice_mut(&mut self.mmap[start..end])
    }

    /// Get slice of per-vertex stats.
    pub fn stats(&self) -> &[T] {
        if self.num_vertices == 0 {
            return &[];
        }
        let start = self.stats_offset;
        let end = start + self.num_vertices * std::mem::size_of::<T>();
        bytemuck::cast_slice(&self.mmap[start..end])
    }

    /// Get the read buffer for the current tick (even→A, odd→B).
    pub fn read_buffer(&self, tick: u64) -> &[PacketSlot] {
        if self.total_links == 0 {
            return &[];
        }
        let offset = if tick % 2 == 0 {
            self.buf_a_offset
        } else {
            self.buf_b_offset
        };
        let end = offset + self.total_links * std::mem::size_of::<PacketSlot>();
        bytemuck::cast_slice(&self.mmap[offset..end])
    }

    /// Get the write buffer for the current tick (even→B, odd→A).
    pub fn write_buffer_mut(&mut self, tick: u64) -> &mut [PacketSlot] {
        if self.total_links == 0 {
            return &mut [];
        }
        let offset = if tick % 2 == 0 {
            self.buf_b_offset
        } else {
            self.buf_a_offset
        };
        let end = offset + self.total_links * std::mem::size_of::<PacketSlot>();
        bytemuck::cast_slice_mut(&mut self.mmap[offset..end])
    }

    /// Clear the write buffer for the current tick.
    pub fn clear_write_buffer(&mut self, tick: u64) {
        if self.total_links == 0 {
            return;
        }
        let offset = if tick % 2 == 0 {
            self.buf_b_offset
        } else {
            self.buf_a_offset
        };
        let size = self.total_links * std::mem::size_of::<PacketSlot>();
        unsafe {
            ptr::write_bytes(self.mmap.as_mut_ptr().add(offset), 0, size);
        }
    }

    /// Get raw pointers for parallel access.
    ///
    /// # Safety
    /// Caller must ensure no overlapping writes between threads.
    /// Each vertex should only write to its own state/stats slot and outbound packet slots.
    pub unsafe fn raw_parts(&mut self) -> ArenaRawParts {
        ArenaRawParts {
            base: self.mmap.as_mut_ptr(),
            state_offset: self.state_offset,
            config_offset: self.config_offset,
            stats_offset: self.stats_offset,
            buf_a_offset: self.buf_a_offset,
            buf_b_offset: self.buf_b_offset,
            num_vertices: self.num_vertices,
            total_links: self.total_links,
        }
    }

    pub fn num_vertices(&self) -> usize {
        self.num_vertices
    }

    pub fn total_links(&self) -> usize {
        self.total_links
    }
}

/// Raw pointer parts for parallel access.
pub struct ArenaRawParts {
    pub base: *mut u8,
    pub state_offset: usize,
    pub config_offset: usize,
    pub stats_offset: usize,
    pub buf_a_offset: usize,
    pub buf_b_offset: usize,
    pub num_vertices: usize,
    pub total_links: usize,
}

// Safety: ArenaRawParts contains raw pointers but is only used within
// parallel iteration where each thread accesses disjoint regions.
unsafe impl Send for ArenaRawParts {}
unsafe impl Sync for ArenaRawParts {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_arena_allocation() {
        // Use PacketSlot as all three type params for simplicity
        let arena: SimArena<PacketSlot, PacketSlot, PacketSlot> = SimArena::new(10, 20).unwrap();
        assert_eq!(arena.num_vertices(), 10);
        assert_eq!(arena.total_links(), 20);
    }

    #[test]
    fn test_arena_double_buffer() {
        let mut arena: SimArena<PacketSlot, PacketSlot, PacketSlot> = SimArena::new(4, 8).unwrap();

        // Tick 0: read A, write B
        arena.clear_write_buffer(0);
        {
            let wb = arena.write_buffer_mut(0);
            wb[0] = PacketSlot::new(1, 2, 64, 42);
        }

        // Tick 1: read B (should see what we wrote), write A
        {
            let rb = arena.read_buffer(1);
            assert_eq!(rb[0].src, 1);
            assert_eq!(rb[0].dst, 2);
        }
    }

    #[test]
    fn test_arena_states() {
        let mut arena: SimArena<PacketSlot, PacketSlot, PacketSlot> = SimArena::new(4, 0).unwrap();
        {
            let states = arena.states_mut();
            states[0] = PacketSlot::new(99, 0, 1, 0);
        }
        assert_eq!(arena.states()[0].src, 99);
    }

    #[test]
    fn test_arena_empty() {
        let arena: SimArena<PacketSlot, PacketSlot, PacketSlot> = SimArena::new(0, 0).unwrap();
        assert_eq!(arena.states().len(), 0);
        assert_eq!(arena.read_buffer(0).len(), 0);
    }
}
