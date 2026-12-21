//! SimEngine — discrete-time tick loop with rayon parallelism.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use rayon::prelude::*;

use fabric_graph::FabricGraph;

mod links;
use links::{EngineLinks, Neighbors};

use crate::arena::SimArena;
use crate::error::Result;
use crate::link::LinkTable;
use crate::packet::PacketSlot;
use crate::routing::{RoutingTable, RoutingView};
use crate::stats::{StatFields, StatsCollector, DEFAULT_STATS_BUDGET_BYTES};
use crate::topology::PacketTopology;
use crate::traits::{PortStateMachine, TickContext};

/// Chunk size for parallel iteration over vertices.
const CHUNK_SIZE: usize = 1024;

/// Base pointer stored as usize to avoid Send/Sync issues with `*mut u8`.
/// Converted back to `*mut u8` inside the parallel closure.
/// Safety: Caller must ensure disjoint parallel access.
type BaseAddr = usize;

/// An incast has one forwarding config, one idle NIC config, and a few endpoints.
/// A caller asking for a contiguous configuration slice also owns any later edits to it.
struct RoleConfigs<C> {
    forwarding: C,
    idle_nic: C,
    endpoints: BTreeMap<u32, C>,
    materialized: OnceLock<Vec<C>>,
}

impl<C: Copy> RoleConfigs<C> {
    fn implicit(&self, graph: &(impl PacketTopology + ?Sized), vertex: u32) -> &C {
        self.endpoints.get(&vertex).unwrap_or_else(|| {
            if graph.is_compute_nic(vertex) {
                &self.idle_nic
            } else {
                &self.forwarding
            }
        })
    }

    fn get(&self, graph: &(impl PacketTopology + ?Sized), vertex: u32) -> &C {
        match self.materialized.get() {
            Some(configs) => &configs[vertex as usize],
            None => self.implicit(graph, vertex),
        }
    }

    fn as_slice(&self, graph: &(impl PacketTopology + ?Sized)) -> &[C] {
        self.materialized.get_or_init(|| {
            (0..graph.num_vertices() as u32)
                .map(|vertex| *self.implicit(graph, vertex))
                .collect()
        })
    }
}

/// In a fresh incast only a source, a vertex holding queued packets, or a
/// vertex receiving a packet can change its state. An idle switch still
/// records one queue observation per tick, including at the destination.
struct ActiveIncast<S> {
    sources: Vec<u32>,
    target: u32,
    next: BTreeSet<u32>,
    visited: BTreeSet<u32>,
    written: [Vec<usize>; 2],
    set_observations: fn(&mut S, u64),
    dense_stats: OnceLock<Vec<S>>,
}

impl<S: Copy + Default> ActiveIncast<S> {
    fn complete_stats(&self, routing: &RoutingView, v: u32, mut s: S, elapsed: u64) -> S {
        if v == self.target || !routing.is_compute_nic(v) {
            (self.set_observations)(&mut s, elapsed);
        }
        s
    }
}

/// The simulation engine.
pub struct SimEngine<SM: PortStateMachine, T: ?Sized = FabricGraph> {
    sm: SM,
    graph: Arc<T>,
    arena: SimArena<SM::State, SM::Config, SM::Stats>,
    role_configs: Option<RoleConfigs<SM::Config>>,
    active: Option<ActiveIncast<SM::Stats>>,
    state_exposed_mutably: bool,
    links: EngineLinks<SM>,
    routing: RoutingView,
    full_indexes: OnceLock<(LinkTable, Arc<RoutingTable>)>,
    routing_mode: RoutingMode,
    tick: u64,
    statistics_start_tick: u64,
    /// Packets queued or in flight when statistics were last reset.
    backlog_at_reset: u64,
    stats_collector: StatsCollector<SM::Stats>,
}

/// Exact packet accounting of an engine since its last statistics reset
/// (RT-ARCH-756). Every packet generated in the window, plus the backlog that
/// existed at the reset, is delivered, dropped, blackholed, queued or in
/// flight:
///
/// `generated + backlog_at_reset == delivered + dropped + blackholed + queued + in_flight`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PacketBalance {
    pub generated: u64,
    pub delivered: u64,
    pub dropped: u64,
    pub blackholed: u64,
    /// Packets held in vertex queues now.
    pub queued: u64,
    /// Packets on links: the non-empty slots the next tick reads.
    pub in_flight: u64,
    /// `queued + in_flight` at the last statistics reset.
    pub backlog_at_reset: u64,
}

impl PacketBalance {
    /// Whether every packet is accounted for exactly.
    pub fn is_balanced(&self) -> bool {
        self.generated.checked_add(self.backlog_at_reset)
            == self
                .delivered
                .checked_add(self.dropped)
                .and_then(|n| n.checked_add(self.blackholed))
                .and_then(|n| n.checked_add(self.queued))
                .and_then(|n| n.checked_add(self.in_flight))
    }
}

impl<SM: PortStateMachine, T: PacketTopology + ?Sized> SimEngine<SM, T> {
    /// Create a new simulation engine from a graph and state machine.
    pub fn new(graph: Arc<T>, sm: SM, routing_mode: RoutingMode) -> Result<Self> {
        let (links, routing) = Self::build_indexes(graph.as_ref(), routing_mode)?;
        Self::with_indexes(
            graph,
            sm,
            routing_mode,
            EngineLinks::Complete(links),
            routing.view(),
        )
    }

    fn build_indexes(graph: &T, mode: RoutingMode) -> Result<(LinkTable, Arc<RoutingTable>)> {
        let links = LinkTable::from_topology(graph)?;
        let routing = Arc::new(RoutingTable::from_topology(graph, &links, mode)?);
        Ok((links, routing))
    }

    fn with_indexes(
        graph: Arc<T>,
        sm: SM,
        routing_mode: RoutingMode,
        links: EngineLinks<SM>,
        routing: RoutingView,
    ) -> Result<Self> {
        let nv = graph.num_vertices() as usize;
        let total_links = links.total_links();
        let arena = SimArena::new(nv, total_links)?;

        let stats_collector = StatsCollector::for_memory_budget(nv, DEFAULT_STATS_BUDGET_BYTES);

        Ok(Self {
            sm,
            graph,
            arena,
            role_configs: None,
            active: None,
            state_exposed_mutably: false,
            full_indexes: OnceLock::new(),
            links,
            routing,
            routing_mode,
            tick: 0,
            statistics_start_tick: 0,
            backlog_at_reset: 0,
            stats_collector,
        })
    }

    /// Get mutable access to per-vertex configs for scenario setup.
    pub fn configs_mut(&mut self) -> &mut [SM::Config] {
        self.finish_active_incast();
        if let Some(roles) = &mut self.role_configs {
            roles.as_slice(self.graph.as_ref());
            roles.materialized.get_mut().expect("just initialized")
        } else {
            self.arena.configs_mut()
        }
    }

    /// Get per-vertex configs.
    pub fn configs(&self) -> &[SM::Config] {
        match &self.role_configs {
            Some(roles) => roles.as_slice(self.graph.as_ref()),
            None => self.arena.configs(),
        }
    }

    /// Get one vertex's current configuration.
    pub fn config_for(&self, vertex: u32) -> Option<&SM::Config> {
        if vertex as usize >= self.arena.num_vertices() {
            return None;
        }
        Some(match &self.role_configs {
            Some(roles) => roles.get(self.graph.as_ref(), vertex),
            None => &self.arena.configs()[vertex as usize],
        })
    }

    pub(crate) fn configure_vertex_roles(
        &mut self,
        forwarding: SM::Config,
        idle_nic: SM::Config,
        endpoints: BTreeMap<u32, SM::Config>,
    ) {
        self.finish_active_incast();
        self.role_configs = Some(RoleConfigs {
            forwarding,
            idle_nic,
            endpoints,
            materialized: OnceLock::new(),
        });
    }

    pub(crate) fn start_active_incast(
        &mut self,
        sources: &[u32],
        target: u32,
        set_observations: fn(&mut SM::Stats, u64),
    ) {
        if self.tick == 0 && !self.state_exposed_mutably {
            self.active = Some(ActiveIncast {
                sources: sources.to_vec(),
                target,
                next: BTreeSet::new(),
                visited: BTreeSet::new(),
                written: Default::default(),
                set_observations,
                dense_stats: OnceLock::new(),
            });
        }
    }

    fn finish_active_incast(&mut self) {
        if let Some(active) = self.active.take() {
            if self.routing.full_table().is_none() {
                // Arbitrary caller edits can send packets beyond the configured
                // flows. Move both buffers and every touched vertex into the
                // complete graph before exposing mutable state.
                self.expand_flow_buffers(&active);
            }
            let elapsed = self.tick - self.statistics_start_tick;
            if elapsed > 0 {
                for (v, stat) in self.arena.stats_mut().iter_mut().enumerate() {
                    *stat = active.complete_stats(&self.routing, v as u32, *stat, elapsed);
                }
            }
        }
    }

    fn expand_flow_buffers(&mut self, active: &ActiveIncast<SM::Stats>) {
        self.full_indexes();
        let (links, routing) = self.full_indexes.take().expect("full indexes initialized");
        let mut expanded = SimArena::new(self.num_vertices(), links.total_links())
            .expect("allocating the requested full packet buffers");
        for &v in &active.visited {
            let i = v as usize;
            expanded.states_mut()[i] = self.arena.states()[i];
            expanded.stats_mut()[i] = self.arena.stats()[i];
        }
        let EngineLinks::Fixed(local_links, _) = &self.links else {
            unreachable!("expanding fixed flow slots")
        };
        for (parity, written) in active.written.iter().enumerate() {
            let old = self.arena.read_buffer((parity ^ 1) as u64);
            let new = expanded.write_buffer_mut(parity as u64);
            for &slot in written {
                let (v, local) = local_links.coordinates(slot).expect("written flow slot");
                new[links.global_link_idx(v, local)] = old[slot];
            }
        }
        self.arena = expanded;
        self.links = EngineLinks::Complete(links);
        self.routing = routing.view();
    }

    fn full_indexes(&self) -> &(LinkTable, Arc<RoutingTable>) {
        self.full_indexes.get_or_init(|| {
            Self::build_indexes(self.graph.as_ref(), self.routing_mode)
                .expect("complete indexes of a checked immutable packet topology")
        })
    }

    /// Get per-vertex states.
    pub fn states(&self) -> &[SM::State] {
        self.arena.states()
    }

    /// Get mutable access to per-vertex states.
    pub fn states_mut(&mut self) -> &mut [SM::State] {
        self.finish_active_incast();
        self.state_exposed_mutably = true;
        self.arena.states_mut()
    }

    /// Get per-vertex stats.
    pub fn stats(&self) -> &[SM::Stats] {
        match &self.active {
            Some(active) => active.dense_stats.get_or_init(|| {
                (0..self.num_vertices())
                    .map(|v| self.stats_for(v as u32).unwrap())
                    .collect()
            }),
            None => self.arena.stats(),
        }
    }

    /// Read one vertex, including its observations during idle ticks.
    pub fn stats_for(&self, v: u32) -> Option<SM::Stats> {
        let stat = *self.arena.stats().get(v as usize)?;
        Some(match &self.active {
            Some(active) => active.complete_stats(
                &self.routing,
                v,
                stat,
                self.tick - self.statistics_start_tick,
            ),
            None => stat,
        })
    }

    /// Start fresh statistics at the next transition, preserving queued packets,
    /// link buffers, configuration and simulation time. Historical samples are cleared.
    pub fn reset_statistics(&mut self) {
        self.backlog_at_reset = self.queued_packets() + self.in_flight_packets();
        if let Some(active) = &mut self.active {
            active.dense_stats.take();
            for &v in &active.visited {
                self.arena.stats_mut()[v as usize] = SM::Stats::default();
            }
        } else {
            self.arena.stats_mut().fill(SM::Stats::default());
        }
        self.stats_collector.clear();
        self.statistics_start_tick = self.tick;
    }

    /// Packets held in every vertex's queues now.
    pub fn queued_packets(&self) -> u64 {
        if let Some(active) = &self.active {
            return active
                .next
                .iter()
                .map(|&v| {
                    u64::from(self.sm.queued(
                        &self.arena.states()[v as usize],
                        self.config_for(v).unwrap(),
                    ))
                })
                .sum();
        }
        self.arena
            .states()
            .iter()
            .enumerate()
            .map(|(v, state)| {
                let config = self.config_for(v as u32).expect("arena vertex");
                u64::from(self.sm.queued(state, config))
            })
            .sum()
    }

    /// Packets on links now: the non-empty slots the next tick reads.
    pub fn in_flight_packets(&self) -> u64 {
        if let Some(active) = &self.active {
            return active.written[((self.tick & 1) ^ 1) as usize].len() as u64;
        }
        self.arena
            .read_buffer(self.tick)
            .iter()
            .filter(|slot| !slot.is_empty())
            .count() as u64
    }

    /// The engine's routing table.
    pub fn routing(&self) -> &RoutingTable {
        self.routing
            .full_table()
            .unwrap_or_else(|| &self.full_indexes().1)
    }

    /// The routing mode the engine's routing table was built with.
    pub fn routing_mode(&self) -> RoutingMode {
        self.routing_mode
    }

    /// First transition tick included in current statistics. Together with
    /// [`Self::tick`], this identifies the half-open execution interval.
    pub fn statistics_start_tick(&self) -> u64 {
        self.statistics_start_tick
    }

    /// Get the current tick.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Get a reference to the graph.
    pub fn graph(&self) -> &T {
        &self.graph
    }

    /// Get a reference to the link table.
    pub fn links(&self) -> &LinkTable {
        match &self.links {
            EngineLinks::Complete(links) => links,
            EngineLinks::Fixed(_, _) => &self.full_indexes().0,
        }
    }

    /// Get a reference to the stats collector.
    pub fn stats_collector(&self) -> &StatsCollector<SM::Stats> {
        &self.stats_collector
    }

    /// Number of vertices.
    pub fn num_vertices(&self) -> usize {
        self.arena.num_vertices()
    }

    /// Arena layout of `tick`: the read buffer is the one the previous tick
    /// wrote.
    fn tick_layout(&mut self, tick: u64) -> TickLayout {
        // Safety: only addresses are taken here; `tick_vertex` dereferences
        // them under its own contract.
        let raw = unsafe { self.arena.raw_parts() };
        let (read_buf_offset, write_buf_offset) = if tick % 2 == 0 {
            (raw.buf_a_offset, raw.buf_b_offset)
        } else {
            (raw.buf_b_offset, raw.buf_a_offset)
        };
        TickLayout {
            base: raw.base as BaseAddr,
            state_offset: raw.state_offset,
            config_offset: raw.config_offset,
            stats_offset: raw.stats_offset,
            read_buf_offset,
            write_buf_offset,
            total_links: raw.total_links,
        }
    }

    /// Advance the simulation by one tick, vertices in parallel.
    pub fn step(&mut self) {
        self.step_with(true);
    }

    fn step_with(&mut self, parallel: bool) {
        if let Some(active) = self.active.take() {
            self.step_active_incast(active, parallel);
            return;
        }
        let tick = self.tick;
        let nv = self.arena.num_vertices();
        if nv == 0 {
            self.tick += 1;
            return;
        }

        // 1. Clear write buffer
        self.arena.clear_write_buffer(tick);

        // 2. Tick every vertex. Each vertex writes only its own state/stats
        // slot and its own outbound slots in the write buffer; the read
        // buffer is only read.
        let layout = self.tick_layout(tick);
        let routing_view = self.routing.clone();
        let sm = &self.sm;
        let links = &self.links;
        let roles = self.role_configs.as_ref();
        let graph = self.graph.as_ref();
        let visit = |v: usize| {
            let config = roles.map(|roles| roles.get(graph, v as u32));
            // Safety: every vertex index is visited exactly once per tick.
            unsafe {
                tick_vertex::<_, false>(
                    sm,
                    links,
                    &routing_view,
                    layout,
                    tick,
                    v as u32,
                    config,
                    |_, _| {},
                );
            }
        };
        if parallel {
            (0..nv)
                .into_par_iter()
                .with_min_len(CHUNK_SIZE)
                .for_each(visit);
        } else {
            (0..nv).for_each(visit);
        }

        // 3. Sample stats periodically
        self.stats_collector.maybe_sample(tick, self.arena.stats());

        self.tick += 1;
    }

    fn step_active_incast(&mut self, mut active: ActiveIncast<SM::Stats>, parallel: bool) {
        let tick = self.tick;
        let parity = (tick & 1) as usize;
        let written = &mut active.written[parity];
        let buffer = self.arena.write_buffer_mut(tick);
        for index in written.drain(..) {
            buffer[index] = PacketSlot::default();
        }
        active.dense_stats.take();
        let mut scheduled = std::mem::take(&mut active.next);
        scheduled.extend(&active.sources);
        let routing = self.routing.clone();
        let layout = self.tick_layout(tick);
        let scheduled: Vec<_> = scheduled.into_iter().collect();
        active.visited.extend(scheduled.iter().copied());
        let roles = self.role_configs.as_ref().expect("configured incast");
        let graph = self.graph.as_ref();
        let sm = &self.sm;
        let links = &self.links;
        let run_chunk = |vertices: &[u32]| {
            let mut emitted = Vec::new();
            let mut queued = Vec::new();
            for &v in vertices {
                // Selected vertices are unique across all chunks. Each reads the
                // previous tick's input and writes only its own outgoing slots.
                let retained = unsafe {
                    tick_vertex::<_, true>(
                        sm,
                        links,
                        &routing,
                        layout,
                        tick,
                        v,
                        Some(roles.get(graph, v)),
                        |index, peer| emitted.push((index, peer)),
                    )
                };
                if retained {
                    queued.push(v);
                }
            }
            (emitted, queued)
        };
        let mut record = |(emitted, queued): (Vec<(usize, u32)>, Vec<u32>)| {
            active.next.extend(queued);
            for (index, peer) in emitted {
                written.push(index);
                active.next.insert(peer);
            }
        };
        if parallel {
            scheduled
                .par_chunks(CHUNK_SIZE)
                .map(run_chunk)
                .collect::<Vec<_>>()
                .into_iter()
                .for_each(record);
        } else {
            record(run_chunk(&scheduled));
        }
        self.tick += 1;
        if self.stats_collector.should_sample(tick) {
            let elapsed = self.tick - self.statistics_start_tick;
            let rows = active
                .visited
                .iter()
                .map(|&v| {
                    (
                        v,
                        active.complete_stats(
                            &self.routing,
                            v,
                            self.arena.stats()[v as usize],
                            elapsed,
                        ),
                    )
                })
                .collect();
            let routing = self.routing.clone();
            let target = active.target;
            let set_observations = active.set_observations;
            let default = Arc::new(move |v| {
                let mut stat = SM::Stats::default();
                if v == target || !routing.is_compute_nic(v) {
                    set_observations(&mut stat, elapsed);
                }
                stat
            });
            self.stats_collector.sample_sparse(tick, default, rows);
        }
        self.active = Some(active);
    }

    /// Debug: read a packet from the read buffer at the given global link index.
    pub fn debug_read_buffer(&self, global_idx: usize) -> PacketSlot {
        self.debug_write_buffer(self.tick, global_idx)
    }

    /// Read a canonical global link coordinate in the buffer consumed at `tick`.
    pub fn debug_write_buffer(&self, tick: u64, global_idx: usize) -> PacketSlot {
        let slot = if self.routing.full_table().is_some() {
            global_idx
        } else {
            let Some((v, local)) = self.full_indexes().0.coordinates(global_idx) else {
                return PacketSlot::default();
            };
            self.links.slot(v, local)
        };
        self.arena
            .read_buffer(tick)
            .get(slot)
            .copied()
            .unwrap_or_default()
    }

    /// Run the simulation for N ticks.
    pub fn run(&mut self, num_ticks: u64) {
        for _ in 0..num_ticks {
            self.step();
        }
    }

    /// Sequential step: the same tick body as [`Self::step`], without rayon.
    pub fn step_sequential(&mut self) {
        self.step_with(false);
    }
}

impl SimEngine<crate::machines::UnifiedSm, dyn PacketTopology> {
    pub(crate) fn for_selected_incast(
        graph: Arc<dyn PacketTopology>,
        mode: RoutingMode,
        selection: &crate::scenarios::IncastConfiguration,
    ) -> Result<Self> {
        let (links, routing) = RoutingView::for_incast(Arc::clone(&graph), mode, selection)?;
        Self::with_indexes(
            graph,
            crate::machines::UnifiedSm::new(),
            mode,
            EngineLinks::Fixed(links, crate::machines::UnifiedSm::tick_flow),
            routing,
        )
    }
}

/// Arena addresses and buffer roles of one tick.
#[derive(Clone, Copy)]
struct TickLayout {
    base: BaseAddr,
    state_offset: usize,
    config_offset: usize,
    stats_offset: usize,
    read_buf_offset: usize,
    write_buf_offset: usize,
    total_links: usize,
}

thread_local! {
    /// Per-thread inbound/outbound scratch, grown to the largest degree seen
    /// and reused by every vertex this thread ticks (RT-ARCH-756).
    static SCRATCH: std::cell::RefCell<(Vec<PacketSlot>, Vec<PacketSlot>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
    #[cfg(test)]
    static VERTEX_TRANSITIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Tick vertex `v`: gather its inbound slots from the read buffer, run the
/// state machine, scatter its outbound slots to the write buffer.
///
/// # Safety
/// `layout` must describe the live arena of this tick, and no other thread
/// may tick `v` concurrently.
unsafe fn tick_vertex<SM: PortStateMachine, const TRACK_QUEUE: bool>(
    sm: &SM,
    links: &EngineLinks<SM>,
    routing: &crate::routing::RoutingView,
    layout: TickLayout,
    tick: u64,
    v: u32,
    role_config: Option<&SM::Config>,
    mut emitted: impl FnMut(usize, u32),
) -> bool {
    #[cfg(test)]
    VERTEX_TRANSITIONS.with(|count| count.set(count.get() + 1));
    let base = layout.base as *mut u8;
    let vi = v as usize;
    let state = &mut *(base.add(layout.state_offset + vi * std::mem::size_of::<SM::State>())
        as *mut SM::State);
    let config = role_config.unwrap_or_else(|| {
        &*(base.add(layout.config_offset + vi * std::mem::size_of::<SM::Config>())
            as *const SM::Config)
    });
    let stats = &mut *(base.add(layout.stats_offset + vi * std::mem::size_of::<SM::Stats>())
        as *mut SM::Stats);
    let pkt_size = std::mem::size_of::<PacketSlot>();
    let v_links = links.neighbors(v);
    let num_links = v_links.len();

    SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        let (inbound, outbound) = &mut *scratch;
        if inbound.len() < num_links {
            let degree = links.max_degree().max(num_links);
            inbound.resize(degree, PacketSlot::default());
            outbound.resize(degree, PacketSlot::default());
        }
        let inbound = &mut inbound[..num_links];
        let outbound = &mut outbound[..num_links];
        outbound.fill(PacketSlot::default());

        // Gather inbound packets from the read buffer via reverse_link_idx.
        for (li, slot) in inbound.iter_mut().enumerate() {
            let (peer, reverse) = v_links.peer(li);
            let neighbor_global = links.slot(peer, usize::from(reverse));
            *slot = if neighbor_global < layout.total_links {
                *(base.add(layout.read_buf_offset + neighbor_global * pkt_size)
                    as *const PacketSlot)
            } else {
                PacketSlot::default()
            };
        }

        match &v_links {
            Neighbors::Complete(row) => {
                let ctx = TickContext {
                    vertex_idx: v,
                    tick,
                    links: row,
                    routing,
                };
                sm.tick(state, config, stats, inbound, outbound, &ctx);
            }
            Neighbors::Fixed(_, transition) => {
                transition(
                    sm, state, config, stats, inbound, outbound, v, tick, routing,
                );
            }
        }

        // Scatter outbound packets to the write buffer.
        for (li, pkt) in outbound.iter().enumerate() {
            if !pkt.is_empty() {
                let global_idx = links.slot(v, li);
                if global_idx < layout.total_links {
                    *(base.add(layout.write_buf_offset + global_idx * pkt_size)
                        as *mut PacketSlot) = *pkt;
                    emitted(global_idx, v_links.peer(li).0);
                }
            }
        }
    });
    TRACK_QUEUE && sm.queued(state, config) != 0
}

impl<SM: PortStateMachine, T: PacketTopology + ?Sized> SimEngine<SM, T>
where
    SM::Stats: StatFields,
{
    /// Exact packet accounting since the last statistics reset.
    pub fn packet_balance(&self) -> PacketBalance {
        let mut balance = PacketBalance {
            queued: self.queued_packets(),
            in_flight: self.in_flight_packets(),
            backlog_at_reset: self.backlog_at_reset,
            ..PacketBalance::default()
        };
        let mut add = |stat: &SM::Stats| {
            balance.generated += stat.packets_generated();
            balance.delivered += stat.packets_delivered();
            balance.dropped += stat.packets_dropped();
            balance.blackholed += stat.packets_blackholed();
        };
        if let Some(active) = &self.active {
            for &v in &active.visited {
                add(&self.arena.stats()[v as usize]);
            }
        } else {
            self.arena.stats().iter().for_each(add);
        }
        balance
    }
}

/// Routing mode for the simulation engine.
#[derive(Clone, Copy, Debug)]
pub enum RoutingMode {
    /// Valley-free (up/down) paths over persisted switch tier roles; hops to
    /// or between Generic or untiered switches are lateral. A vertex that can
    /// still descend to the destination takes a shortest descent even when a
    /// climb would be shorter, so paths are not always the shortest
    /// valley-free ones (see [`crate::routing`]).
    FatTree,
    /// Shortest paths in hops over any topology.
    ShortestPath,
}

#[cfg(test)]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId,
        HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
        VertexId,
    };
    use tempfile::TempDir;

    use super::*;
    use crate::machines::store_forward::SwitchPortConfig;
    use crate::machines::traffic_source::SourceConfig;
    use crate::machines::{UnifiedConfig, UnifiedSm};

    thread_local! {
        static COUNTING: Cell<bool> = const { Cell::new(false) };
        static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    }

    /// Counts this thread's allocations while `COUNTING` is set. The
    /// thread-locals are const-initialized `Cell`s without destructors, so
    /// counting never allocates or registers anything itself.
    struct CountingAllocator;

    fn count_allocation() {
        let _ = COUNTING.try_with(|counting| {
            if counting.get() {
                let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
            }
        });
    }

    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count_allocation();
            System.alloc(layout)
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count_allocation();
            System.alloc_zeroed(layout)
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            count_allocation();
            System.realloc(ptr, layout, new_size)
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout)
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    const NICS: usize = 6;

    /// `NICS` compute NICs cabled to one switch vertex.
    fn star() -> (TempDir, Arc<FabricGraph>) {
        let dir = TempDir::new().unwrap();
        let switch = HierarchyNodeId::from_stable_name("star-switch");
        let mut nodes = vec![HierarchyNodeSpec::new(
            switch,
            None,
            HierarchyKind::Switch,
            0,
            0,
            "star-switch",
        )];
        let owners: Vec<_> = (0..NICS)
            .map(|i| HierarchyNodeId::from_stable_name(&format!("star-host-{i}")))
            .collect();
        for (i, owner) in owners.iter().enumerate() {
            nodes.push(HierarchyNodeSpec::new(
                *owner,
                None,
                HierarchyKind::Compute,
                i as u32 + 1,
                i as u32 + 1,
                format!("host-{i}"),
            ));
        }
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "star".into(),
                num_vertices: NICS as u64 + 1,
                estimated_edges: NICS as u64,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(nodes, ReachabilityScopeContract::Global)
            .unwrap();
        let hub = VertexId::from_path("hub");
        let nics: Vec<_> = (0..NICS)
            .map(|i| VertexId::from_path(&format!("nic-{i}")))
            .collect();
        for (i, nic) in nics.iter().enumerate() {
            builder
                .add_vertex(
                    *nic,
                    VertexAttrs::new(NodeType::ComputeNic, format!("nic-{i}"))
                        .with_parent_id(owners[i]),
                )
                .unwrap();
        }
        builder
            .add_vertex(
                hub,
                VertexAttrs::new(NodeType::GenericPort, "hub").with_parent_id(switch),
            )
            .unwrap();
        builder.vertices_complete().unwrap();
        for (i, nic) in nics.iter().enumerate() {
            builder
                .add_edge(
                    EdgeId::from_vertices(*nic, hub, 0),
                    *nic,
                    hub,
                    EdgeAttrs::new(format!("star-cable-{i}"), 0, 100),
                )
                .unwrap();
        }
        builder.finish().unwrap();
        let graph = Arc::new(FabricGraph::open(dir.path()).unwrap());
        (dir, graph)
    }

    /// Every NIC but the last sends to the last through the hub.
    fn incast(graph: &Arc<FabricGraph>) -> SimEngine<UnifiedSm> {
        let mut engine = SimEngine::new(
            Arc::clone(graph),
            UnifiedSm::new(),
            RoutingMode::ShortestPath,
        )
        .unwrap();
        let switch = UnifiedConfig::switch(SwitchPortConfig {
            max_queue_depth: 4,
            _pad: 0,
        });
        let mut target = None;
        for v in 0..graph.num_vertices() as u32 {
            let vertex = graph.vertex(v).unwrap();
            if vertex.node_type() != NodeType::ComputeNic || vertex.path() == "nic-5" {
                engine.configs_mut()[v as usize] = switch;
            }
            if vertex.path() == "nic-5" {
                target = Some(v);
            }
        }
        let target = target.unwrap();
        for v in 0..graph.num_vertices() as u32 {
            let vertex = graph.vertex(v).unwrap();
            if vertex.node_type() == NodeType::ComputeNic && v != target {
                engine.configs_mut()[v as usize] = UnifiedConfig::source(SourceConfig {
                    dst: target,
                    packet_size: 64,
                    send_interval: 2,
                });
            }
        }
        engine
    }

    #[test]
    fn fixed_incast_uses_only_flow_link_buffers_and_preserves_full_views() {
        let (_dir, graph) = star();
        let graph: Arc<dyn PacketTopology> = graph;
        let mode = RoutingMode::ShortestPath;
        let mut reference = SimEngine::new(graph.clone(), UnifiedSm::new(), mode).unwrap();
        let scenario = crate::scenarios::IncastScenario {
            num_senders: 1,
            ..Default::default()
        };
        let selected = scenario.configure(&mut reference).unwrap();
        let _ = reference.configs_mut();
        let mut planned = SimEngine::for_selected_incast(graph, mode, &selected).unwrap();
        let actual = scenario.configure(&mut planned).unwrap();
        assert_eq!(actual.senders, selected.senders);
        assert!(
            planned.arena.total_links() < reference.arena.total_links(),
            "packet buffers must cover only vertices on the selected flow"
        );
        for tick in 0..25 {
            planned.step();
            reference.step_sequential();
            assert_eq!(
                planned.links().total_links(),
                reference.links().total_links()
            );
            for i in 0..reference.links().total_links() {
                for t in [tick, tick + 1] {
                    assert_eq!(
                        bytemuck::bytes_of(&planned.debug_write_buffer(t, i)),
                        bytemuck::bytes_of(&reference.debug_write_buffer(t, i))
                    );
                }
            }
            assert_eq!(planned.packet_balance(), reference.packet_balance());
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(planned.stats()),
                bytemuck::cast_slice::<_, u8>(reference.stats())
            );
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(planned.states()),
                bytemuck::cast_slice::<_, u8>(reference.states())
            );
            if tick == 10 {
                planned.reset_statistics();
                reference.reset_statistics();
            }
            if tick == 17 {
                planned.configs_mut()[actual.target as usize] = UnifiedConfig::default();
                reference.configs_mut()[actual.target as usize] = UnifiedConfig::default();
            }
        }
    }

    #[test]
    fn fresh_one_sender_incast_ticks_only_the_sender_on_its_first_transition() {
        let (_dir, graph) = star();
        let mut engine =
            SimEngine::new(graph.clone(), UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
        let scenario = crate::scenarios::IncastScenario {
            num_senders: 1,
            ..Default::default()
        };
        let selection = scenario.configure(&mut engine).unwrap();
        let mut dense = SimEngine::new(graph, UnifiedSm::new(), RoutingMode::ShortestPath).unwrap();
        scenario.configure(&mut dense).unwrap();
        let _ = dense.configs_mut();
        for tick in 0..27 {
            VERTEX_TRANSITIONS.with(|count| count.set(0));
            if tick % 2 == 0 {
                engine.step_sequential();
            } else {
                engine.step();
            }
            if tick == 0 {
                assert_eq!(
                    VERTEX_TRANSITIONS.with(|count| count.get()),
                    1,
                    "only the sender can transition on the first tick"
                );
            }
            dense.step_sequential();
            for index in 0..dense.links().total_links() {
                assert_eq!(
                    bytemuck::bytes_of(&engine.debug_read_buffer(index)),
                    bytemuck::bytes_of(&dense.debug_read_buffer(index))
                );
            }
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(engine.states()),
                bytemuck::cast_slice::<_, u8>(dense.states())
            );
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(engine.stats()),
                bytemuck::cast_slice::<_, u8>(dense.stats())
            );
            assert_eq!(engine.packet_balance(), dense.packet_balance());
            let samples = |engine: &SimEngine<UnifiedSm>| {
                engine
                    .stats_collector()
                    .timeseries(selection.target)
                    .into_iter()
                    .map(|(tick, stat)| (tick, bytemuck::bytes_of(&stat).to_vec()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(samples(&engine), samples(&dense));
            if tick == 12 {
                engine.reset_statistics();
                dense.reset_statistics();
            }
            if tick == 20 {
                engine.configs_mut()[selection.senders[0] as usize] = UnifiedConfig::default();
                dense.configs_mut()[selection.senders[0] as usize] = UnifiedConfig::default();
            }
        }
    }

    #[test]
    fn sequential_step_allocates_nothing_per_vertex() {
        let (_dir, graph) = star();
        let mut engine = incast(&graph);
        for _ in 0..20 {
            engine.step_sequential();
        }
        let samples_before = engine.stats_collector().count();
        COUNTING.with(|counting| counting.set(true));
        for _ in 0..100 {
            engine.step_sequential();
        }
        COUNTING.with(|counting| counting.set(false));
        let allocations = ALLOCATIONS.with(Cell::get);
        let samples = (engine.stats_collector().count() - samples_before) as u64;
        assert_eq!(samples, 10);
        assert!(engine.packet_balance().delivered > 0);
        assert!(
            allocations <= samples,
            "{allocations} allocations in 100 ticks of {} vertices ({samples} samples)",
            graph.num_vertices()
        );
    }

    #[test]
    fn parallel_and_sequential_steps_agree() {
        let (_dir, graph) = star();
        let mut parallel = incast(&graph);
        let mut sequential = incast(&graph);
        for tick in 0..200 {
            parallel.step();
            sequential.step_sequential();
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(parallel.stats()),
                bytemuck::cast_slice::<_, u8>(sequential.stats()),
                "stats at tick {tick}"
            );
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(parallel.states()),
                bytemuck::cast_slice::<_, u8>(sequential.states()),
                "states at tick {tick}"
            );
            for link in 0..parallel.links().total_links() {
                assert_eq!(
                    bytemuck::bytes_of(&parallel.debug_read_buffer(link)),
                    bytemuck::bytes_of(&sequential.debug_read_buffer(link)),
                    "link {link} at tick {tick}"
                );
            }
        }
        assert!(parallel.packet_balance().delivered > 0);
    }
}
