//! Stats collection and aggregation.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, OnceLock},
};

use bytemuck::{Pod, Zeroable};
use fabric_graph::{FabricGraph, GraphError, HierarchyKind, HierarchyNodeId, NodeType};
use serde::{Deserialize, Serialize};

use crate::engine::{RoutingMode, SimEngine};
use crate::topology::PacketTopology;
use crate::traits::PortStateMachine;

/// Half-open interval `[start, stop)` of engine transition ticks (from 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickWindow {
    pub start: u64,
    pub stop: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Routing {
    FatTree,
    ShortestPath,
}

impl From<RoutingMode> for Routing {
    fn from(mode: RoutingMode) -> Self {
        match mode {
            RoutingMode::FatTree => Routing::FatTree,
            RoutingMode::ShortestPath => Routing::ShortestPath,
        }
    }
}

/// The link and switch service model a packet run executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkModel {
    /// One packet per link direction per tick, whatever the packet size or
    /// the link rate; no rate, latency or serialization is modeled
    /// (RT-ARCH-749 owns a timed model).
    UnitCapacity,
}

/// The exact population and persisted reachability obligation of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacketDomain {
    /// Always `whole-graph`: every vertex is simulated and aggregated.
    pub kind: String,
    /// `global`, or `domains:<n>` for the persisted domain contract.
    pub reachability_scope: String,
    pub vertices: u64,
    pub routing: Routing,
    pub link_model: LinkModel,
}

impl PacketDomain {
    pub fn of(graph: &FabricGraph, routing: RoutingMode) -> Result<Self, AggregationError> {
        Self::of_topology(graph, routing)
    }

    fn of_topology(
        graph: &(impl PacketTopology + ?Sized),
        routing: RoutingMode,
    ) -> Result<Self, AggregationError> {
        let scope = graph
            .scope()
            .map_err(|source| AggregationError::DomainUnavailable { source })?;
        Ok(Self {
            kind: "whole-graph".to_string(),
            reachability_scope: if scope.is_global() {
                "global".to_string()
            } else {
                format!("domains:{}", scope.domain_count())
            },
            vertices: graph.num_vertices(),
            routing: routing.into(),
            link_model: LinkModel::UnitCapacity,
        })
    }
}

/// The statistics window and reachability domain an aggregate covers. Every
/// aggregate states both; there is no unscoped aggregation.
///
/// RT-ARCH-171: a window is never a caller label. It is `Some` only when the
/// scope was read from the engine whose statistics are aggregated, and `None`
/// when the caller supplied the statistics, so no execution window is attested.
/// A scope with a chosen window cannot be constructed:
///
/// ```compile_fail
/// use fabric_sim::stats::{AggregateScope, LinkModel, PacketDomain, Routing, TickWindow};
/// let _ = AggregateScope {
///     window: Some(TickWindow { start: 0, stop: 1_000_000 }),
///     domain: PacketDomain {
///         kind: "whole-graph".into(),
///         reachability_scope: "global".into(),
///         vertices: 0,
///         routing: Routing::FatTree,
///         link_model: LinkModel::UnitCapacity,
///     },
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AggregateScope {
    window: Option<TickWindow>,
    domain: PacketDomain,
}

impl AggregateScope {
    /// The scope of an engine's current statistics: every transition since
    /// the last statistics reset, over the engine's graph and routing.
    pub fn of_engine<SM: PortStateMachine>(
        engine: &SimEngine<SM>,
    ) -> Result<Self, AggregationError> {
        Self::of_topology_engine(engine)
    }

    fn of_topology_engine<SM: PortStateMachine, T: PacketTopology + ?Sized>(
        engine: &SimEngine<SM, T>,
    ) -> Result<Self, AggregationError> {
        let window = TickWindow {
            start: engine.statistics_start_tick(),
            stop: engine.tick(),
        };
        if window.start > window.stop {
            return Err(AggregationError::InvalidWindow { window });
        }
        Ok(Self {
            window: Some(window),
            domain: PacketDomain::of_topology(engine.graph(), engine.routing_mode())?,
        })
    }

    /// Caller-supplied statistics over `graph`: the domain is checked against
    /// the graph, and no window is attested.
    fn unattested(graph: &FabricGraph, routing: RoutingMode) -> Result<Self, AggregationError> {
        Ok(Self {
            window: None,
            domain: PacketDomain::of(graph, routing)?,
        })
    }

    /// The exact engine execution window, or `None` when unattested.
    pub fn window(&self) -> Option<TickWindow> {
        self.window
    }

    pub fn domain(&self) -> &PacketDomain {
        &self.domain
    }
}

/// Invalid statistics buffer configuration or snapshot shape.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StatsCollectorError {
    #[error("statistics buffer capacity must be greater than zero")]
    ZeroCapacity,
    #[error("snapshot has {actual} vertices; expected {expected}")]
    SnapshotCardinality { expected: usize, actual: usize },
}

/// Default memory budget of an engine's statistics ring (RT-ARCH-756).
pub const DEFAULT_STATS_BUDGET_BYTES: usize = 256 << 20;

/// Most snapshots any budgeted ring keeps.
pub const MAX_STATS_SNAPSHOTS: usize = 1000;

struct SparseSnapshot<T> {
    default: Arc<dyn Fn(u32) -> T + Send + Sync>,
    overrides: BTreeMap<u32, T>,
    materialized: OnceLock<Vec<T>>,
}

impl<T: Copy> SparseSnapshot<T> {
    fn value(&self, vertex: u32) -> T {
        if let Some(values) = self.materialized.get() {
            return values[vertex as usize];
        }
        self.overrides
            .get(&vertex)
            .copied()
            .unwrap_or_else(|| (self.default)(vertex))
    }

    fn as_slice(&self, num_vertices: usize) -> &[T] {
        self.materialized.get_or_init(|| {
            let mut overrides = self.overrides.iter().peekable();
            (0..num_vertices)
                .map(|vertex| {
                    let vertex = vertex as u32;
                    overrides
                        .next_if(|(index, _)| **index == vertex)
                        .map(|(_, &value)| value)
                        .unwrap_or_else(|| (self.default)(vertex))
                })
                .collect()
        })
    }
}

/// Ring-buffer stats collector that samples at configurable intervals.
pub struct StatsCollector<T: Copy + Pod + Zeroable + Default> {
    /// Dense snapshot slots. A sparse snapshot leaves its dense slot empty.
    snapshots: Vec<Vec<T>>,
    sparse_snapshots: BTreeMap<usize, SparseSnapshot<T>>,
    /// Tick at which each snapshot was taken
    snapshot_ticks: Vec<u64>,
    /// Maximum number of snapshots to keep
    capacity: usize,
    /// Next write position
    write_pos: usize,
    /// Number of valid snapshots
    count: usize,
    /// Number of vertices per snapshot
    num_vertices: usize,
    /// Sample interval (every N ticks)
    sample_interval: u64,
}

impl<T: Copy + Pod + Zeroable + Default> StatsCollector<T> {
    /// Create a new stats collector.
    ///
    /// # Panics
    /// Panics if `capacity` is zero. Use [`Self::try_new`] for fallible admission.
    pub fn new(num_vertices: usize, capacity: usize) -> Self {
        Self::try_new(num_vertices, capacity).expect("invalid statistics collector capacity")
    }

    /// Create a collector with nonzero snapshot capacity, including empty populations.
    pub fn try_new(num_vertices: usize, capacity: usize) -> Result<Self, StatsCollectorError> {
        if capacity == 0 {
            return Err(StatsCollectorError::ZeroCapacity);
        }
        // Ring headers are small; reserving them up front keeps sampling
        // to one snapshot allocation until the ring is full, and none after.
        let reserve = capacity.min(MAX_STATS_SNAPSHOTS);
        Ok(Self {
            snapshots: Vec::with_capacity(reserve),
            sparse_snapshots: BTreeMap::new(),
            snapshot_ticks: Vec::with_capacity(reserve),
            capacity,
            write_pos: 0,
            count: 0,
            num_vertices,
            sample_interval: 10, // default: sample every 10 ticks
        })
    }

    /// A collector whose full ring fits `budget_bytes`: capacity is
    /// `clamp(budget_bytes / (num_vertices * size_of::<T>()), 1, MAX_STATS_SNAPSHOTS)`.
    pub fn for_memory_budget(num_vertices: usize, budget_bytes: usize) -> Self {
        let snapshot_bytes = num_vertices.saturating_mul(std::mem::size_of::<T>()).max(1);
        let capacity = (budget_bytes / snapshot_bytes).clamp(1, MAX_STATS_SNAPSHOTS);
        Self::new(num_vertices, capacity)
    }

    /// Most snapshots this ring keeps.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Set the sample interval (every N ticks).
    pub fn set_sample_interval(&mut self, interval: u64) {
        self.sample_interval = interval.max(1);
    }

    pub(crate) fn should_sample(&self, tick: u64) -> bool {
        tick % self.sample_interval == 0
    }

    /// Sample at the configured interval.
    ///
    /// # Panics
    /// Panics on a snapshot cardinality mismatch, even on an unsampled tick.
    /// Use [`Self::try_maybe_sample`] for fallible admission.
    pub fn maybe_sample(&mut self, tick: u64, stats: &[T]) {
        self.try_maybe_sample(tick, stats)
            .expect("invalid statistics snapshot");
    }

    /// Validate the snapshot and sample only at the configured interval.
    pub fn try_maybe_sample(&mut self, tick: u64, stats: &[T]) -> Result<(), StatsCollectorError> {
        self.validate_snapshot(stats)?;
        if self.should_sample(tick) {
            self.try_sample(tick, stats)?;
        }
        Ok(())
    }

    /// Force a sample.
    ///
    /// # Panics
    /// Panics on a cardinality mismatch before changing the ring buffer.
    /// Use [`Self::try_sample`] for fallible admission.
    pub fn sample(&mut self, tick: u64, stats: &[T]) {
        self.try_sample(tick, stats)
            .expect("invalid statistics snapshot");
    }

    fn validate_snapshot(&self, stats: &[T]) -> Result<(), StatsCollectorError> {
        if stats.len() != self.num_vertices {
            return Err(StatsCollectorError::SnapshotCardinality {
                expected: self.num_vertices,
                actual: stats.len(),
            });
        }
        Ok(())
    }

    /// Store an exactly shaped snapshot. Rejection leaves the buffer unchanged.
    pub fn try_sample(&mut self, tick: u64, stats: &[T]) -> Result<(), StatsCollectorError> {
        self.validate_snapshot(stats)?;
        let materialized = self
            .sparse_snapshots
            .remove(&self.write_pos)
            .and_then(|snapshot| snapshot.materialized.into_inner());
        let slot = self.write_slot(tick);
        if let Some(materialized) = materialized {
            *slot = materialized;
        }
        if slot.len() == stats.len() {
            slot.copy_from_slice(stats);
        } else {
            *slot = stats.to_vec();
        }
        Ok(())
    }

    /// Store a snapshot with a stable default value per vertex and explicit overrides.
    pub(crate) fn sample_sparse(
        &mut self,
        tick: u64,
        default: Arc<dyn Fn(u32) -> T + Send + Sync>,
        overrides: BTreeMap<u32, T>,
    ) {
        assert!(
            u32::try_from(self.num_vertices.saturating_sub(1)).is_ok(),
            "sparse snapshot population exceeds the vertex index range"
        );
        assert!(
            overrides
                .last_key_value()
                .is_none_or(|(&vertex, _)| (vertex as usize) < self.num_vertices),
            "sparse snapshot override is outside the vertex population"
        );
        let index = self.write_pos;
        *self.write_slot(tick) = Vec::new();
        self.sparse_snapshots.insert(
            index,
            SparseSnapshot {
                default,
                overrides,
                materialized: OnceLock::new(),
            },
        );
    }

    fn write_slot(&mut self, tick: u64) -> &mut Vec<T> {
        let index = self.write_pos;
        if index == self.snapshots.len() {
            self.snapshots.push(Vec::new());
            self.snapshot_ticks.push(tick);
        } else {
            self.snapshot_ticks[index] = tick;
        }
        self.write_pos = (self.write_pos + 1) % self.capacity;
        self.count = (self.count + 1).min(self.capacity);
        &mut self.snapshots[index]
    }

    fn snapshot(&self, index: usize) -> (u64, &[T]) {
        let values = match self.sparse_snapshots.get(&index) {
            Some(snapshot) => snapshot.as_slice(self.num_vertices),
            None => &self.snapshots[index],
        };
        (self.snapshot_ticks[index], values)
    }

    /// Get the latest snapshot.
    pub fn latest(&self) -> Option<(u64, &[T])> {
        if self.count == 0 {
            return None;
        }
        let idx = if self.write_pos == 0 {
            self.snapshots.len() - 1
        } else {
            self.write_pos - 1
        };
        Some(self.snapshot(idx))
    }

    /// Get the snapshot at a specific ring-buffer index (0 = oldest).
    pub fn get(&self, ring_idx: usize) -> Option<(u64, &[T])> {
        self.slot_index(ring_idx).map(|index| self.snapshot(index))
    }

    fn slot_index(&self, ring_idx: usize) -> Option<usize> {
        if ring_idx >= self.count {
            return None;
        }
        Some(if self.count < self.capacity {
            ring_idx
        } else {
            (self.write_pos + ring_idx) % self.capacity
        })
    }

    /// Number of valid snapshots.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Discard historical samples while retaining capacity and sampling interval.
    pub fn clear(&mut self) {
        self.snapshots.clear();
        self.sparse_snapshots.clear();
        self.snapshot_ticks.clear();
        self.write_pos = 0;
        self.count = 0;
    }

    /// Get time-series for a specific vertex across all snapshots.
    /// Returns `(tick, stat)` pairs in chronological order.
    pub fn timeseries(&self, vertex_idx: u32) -> Vec<(u64, T)> {
        let vi = vertex_idx as usize;
        if vi >= self.num_vertices {
            return Vec::new();
        }

        let mut result = Vec::with_capacity(self.count);
        for i in 0..self.count {
            if let Some(index) = self.slot_index(i) {
                let value = match self.sparse_snapshots.get(&index) {
                    Some(snapshot) => snapshot.value(vertex_idx),
                    None => self.snapshots[index][vi],
                };
                result.push((self.snapshot_ticks[index], value));
            }
        }
        result
    }
}

/// Per-tier aggregated stats over one stated window and domain.
#[derive(Debug, Clone, PartialEq)]
pub struct TierAggregate {
    /// The engine execution window, or `None` for unattested statistics.
    pub window: Option<TickWindow>,
    pub domain: PacketDomain,
    pub tier: String,
    pub vertex_count: usize,
    pub total_packets_generated: u64,
    pub total_packets_blocked: u64,
    pub total_packets_forwarded: u64,
    pub total_packets_delivered: u64,
    pub total_packets_dropped: u64,
    pub total_packets_blackholed: u64,
    pub max_queue_depth: u32,
    /// Mean post-service occupancy per actual switch observation, or zero when unobserved.
    pub avg_queue_depth: f64,
    /// Exact numerator for the observation-weighted queue average.
    pub queue_depth_sum: u64,
    /// Actual switch transitions; source and inactive transitions contribute zero.
    pub queue_observations: u64,
}

/// Per-placement aggregated stats over one stated window and domain.
///
/// A vertex's placement is the nearest typed Rack ancestor of its owning
/// device, or the owning device itself when no Rack encloses it, so rackless
/// targets (boards, buses, test fixtures) aggregate too (RT-ARCH-756).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementAggregate {
    /// The engine execution window, or `None` for unattested statistics.
    pub window: Option<TickWindow>,
    pub domain: PacketDomain,
    /// Exact stable hierarchy identity of the placement node.
    pub placement_id: HierarchyNodeId,
    /// Typed kind of the placement node: Rack, or the owning device's kind.
    pub placement_kind: HierarchyKind,
    /// Display-only label. Consumers must key by `placement_id`.
    pub placement_label: String,
    pub vertex_count: usize,
    pub total_packets_generated: u64,
    pub total_packets_blocked: u64,
    pub total_packets_forwarded: u64,
    pub total_packets_delivered: u64,
    pub total_packets_dropped: u64,
    pub total_packets_blackholed: u64,
    pub max_queue_depth: u32,
}

/// The placement of `vertex`: the nearest typed Rack ancestor of its owning
/// device, or the owning device itself.
pub fn vertex_placement(
    graph: &FabricGraph,
    vertex: u32,
) -> Result<fabric_graph::HierarchyNodeRef<'_>, AggregationError> {
    let vertex_ref = graph
        .vertex(vertex)
        .ok_or(AggregationError::MissingVertex { vertex })?;
    let parent = vertex_ref
        .parent_device()
        .map_err(|source| AggregationError::InvalidOwnership { vertex, source })?;
    Ok(parent
        .ancestor_of_kind(HierarchyKind::Rack)
        .unwrap_or(parent))
}

/// Snake-case name of a hierarchy kind, for group labels.
fn kind_name(kind: HierarchyKind) -> String {
    let debug = format!("{kind:?}");
    let mut name = String::with_capacity(debug.len() + 4);
    for (i, c) in debug.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                name.push('_');
            }
            name.push(c.to_ascii_lowercase());
        } else {
            name.push(c);
        }
    }
    name
}

/// Failure to aggregate simulation statistics over a stated scope.
#[derive(Debug, thiserror::Error)]
pub enum AggregationError {
    #[error("statistics window [{}, {}) is inverted", window.start, window.stop)]
    InvalidWindow { window: TickWindow },
    /// RT-ARCH-171: an aggregate whose consumer requires an execution window
    /// was computed from caller-supplied statistics.
    #[error("aggregate states no execution window; only an engine's own statistics attest one")]
    UnattestedWindow,
    #[error("graph has no persisted reachability domain: {source}")]
    DomainUnavailable {
        #[source]
        source: GraphError,
    },
    #[error(
        "stats cardinality {stats_count} does not equal graph vertex cardinality {vertex_count}"
    )]
    CardinalityMismatch {
        vertex_count: u64,
        stats_count: usize,
    },
    #[error("graph vertex cardinality {vertex_count} exceeds this platform's index space")]
    GraphTooLarge { vertex_count: u64 },
    #[error("graph vertex index {vertex} is missing from a validated graph")]
    MissingVertex { vertex: u32 },
    #[error("vertex {vertex} has invalid typed ownership evidence: {source}")]
    InvalidOwnership {
        vertex: u32,
        #[source]
        source: GraphError,
    },
    #[error("placement {placement:?} aggregate overflowed field '{field}'")]
    AggregateOverflow {
        placement: HierarchyNodeId,
        field: &'static str,
    },
    #[error("switch tier table is unavailable: {source}")]
    TiersUnavailable {
        #[source]
        source: GraphError,
    },
}

/// Trait for extracting common stat fields from arbitrary stat types.
pub trait StatFields {
    /// Packets actually generated by source transitions. Non-source types return zero.
    fn packets_generated(&self) -> u64 {
        0
    }
    /// Generation attempts blocked before a packet entered the fabric.
    fn packets_blocked(&self) -> u64 {
        0
    }
    /// Packets sent on toward another vertex; deliveries are not forwarding.
    fn packets_forwarded(&self) -> u64;
    /// Packets consumed at their destination.
    fn packets_delivered(&self) -> u64;
    fn packets_dropped(&self) -> u64;
    /// Packets discarded on arrival at a vertex that cannot accept them.
    fn packets_blackholed(&self) -> u64;
    fn queue_depth_sum(&self) -> u64;
    /// Count of the post-service switch observations represented by the depth sum.
    fn queue_observations(&self) -> u64;
    fn max_queue_depth(&self) -> u32;
}

fn check_cardinality<T>(
    graph: &(impl PacketTopology + ?Sized),
    stats: &[T],
) -> Result<(), AggregationError> {
    let vertex_count = graph.num_vertices();
    let expected = usize::try_from(vertex_count)
        .map_err(|_| AggregationError::GraphTooLarge { vertex_count })?;
    if stats.len() != expected {
        return Err(AggregationError::CardinalityMismatch {
            vertex_count,
            stats_count: stats.len(),
        });
    }
    Ok(())
}

/// Aggregate an engine's own statistics by tier over its exact execution
/// window and domain.
pub fn aggregate_by_tier<SM>(engine: &SimEngine<SM>) -> Result<Vec<TierAggregate>, AggregationError>
where
    SM: PortStateMachine,
    SM::Stats: StatFields,
{
    aggregate_topology_by_tier(engine)
}

pub(crate) fn aggregate_topology_by_tier<SM, T>(
    engine: &SimEngine<SM, T>,
) -> Result<Vec<TierAggregate>, AggregationError>
where
    SM: PortStateMachine,
    SM::Stats: StatFields,
    T: PacketTopology + ?Sized,
{
    let scope = AggregateScope::of_topology_engine(engine)?;
    tier_aggregates(engine.graph(), &scope, engine.stats())
}

/// Aggregate caller-supplied statistics by tier. The result states the graph
/// domain and no window (`window == None`): nothing attests which execution
/// interval the statistics cover.
pub fn aggregate_unattested_by_tier<T: StatFields>(
    graph: &FabricGraph,
    routing: RoutingMode,
    stats: &[T],
) -> Result<Vec<TierAggregate>, AggregationError> {
    tier_aggregates(graph, &AggregateScope::unattested(graph, routing)?, stats)
}

fn tier_aggregates<T: StatFields>(
    graph: &(impl PacketTopology + ?Sized),
    scope: &AggregateScope,
    stats: &[T],
) -> Result<Vec<TierAggregate>, AggregationError> {
    check_cardinality(graph, stats)?;
    let tier_names: Vec<String> = match graph.tiers() {
        Ok(tiers) => tiers
            .into_iter()
            .map(|tier| tier.name.to_string())
            .collect(),
        Err(source) => return Err(AggregationError::TiersUnavailable { source }),
    };
    let mut by_tier: HashMap<TierGroup, TierAggregate> = HashMap::new();

    for (v, stat) in stats.iter().enumerate() {
        let vertex = v as u32;
        let (group, owner_kind) = tier_group(graph, vertex)?;
        let label = match group {
            TierGroup::Endpoint => "endpoint".to_string(),
            TierGroup::Tier(ordinal) => format!(
                "tier:{}",
                tier_names
                    .get(ordinal as usize)
                    .map_or("unknown", String::as_str)
            ),
            TierGroup::Device(_) => format!("device:{}", kind_name(owner_kind)),
        };

        let agg = by_tier.entry(group).or_insert_with(|| TierAggregate {
            window: scope.window,
            domain: scope.domain.clone(),
            tier: label,
            vertex_count: 0,
            total_packets_generated: 0,
            total_packets_blocked: 0,
            total_packets_forwarded: 0,
            total_packets_delivered: 0,
            total_packets_dropped: 0,
            total_packets_blackholed: 0,
            max_queue_depth: 0,
            avg_queue_depth: 0.0,
            queue_depth_sum: 0,
            queue_observations: 0,
        });

        agg.vertex_count += 1;
        agg.total_packets_generated += stat.packets_generated();
        agg.total_packets_blocked += stat.packets_blocked();
        agg.total_packets_forwarded += stat.packets_forwarded();
        agg.total_packets_delivered = agg
            .total_packets_delivered
            .checked_add(stat.packets_delivered())
            .expect("aggregated tier delivery statistics overflow");
        agg.total_packets_dropped += stat.packets_dropped();
        agg.total_packets_blackholed = agg
            .total_packets_blackholed
            .checked_add(stat.packets_blackholed())
            .expect("aggregated tier blackhole statistics overflow");
        agg.max_queue_depth = agg.max_queue_depth.max(stat.max_queue_depth());
        agg.queue_depth_sum = agg
            .queue_depth_sum
            .checked_add(stat.queue_depth_sum())
            .expect("aggregated queue depth statistics overflow");
        agg.queue_observations = agg
            .queue_observations
            .checked_add(stat.queue_observations())
            .expect("aggregated queue observation statistics overflow");
    }

    // Weight each actual queue observation equally, regardless of vertex role or age.
    for agg in by_tier.values_mut() {
        if agg.queue_observations > 0 {
            agg.avg_queue_depth = agg.queue_depth_sum as f64 / agg.queue_observations as f64;
        }
    }

    let mut result: Vec<_> = by_tier.into_iter().collect();
    result.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(result.into_iter().map(|(_, aggregate)| aggregate).collect())
}

/// Tier group of one vertex: ComputeNic endpoints, the persisted switch tier
/// of the nearest tiered owner, or the kind of an untiered owning device.
/// Ordered endpoint, tiers by ordinal, then device kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum TierGroup {
    Endpoint,
    Tier(u32),
    Device(u8),
}

fn tier_group(
    graph: &(impl PacketTopology + ?Sized),
    vertex: u32,
) -> Result<(TierGroup, HierarchyKind), AggregationError> {
    let vertex_ref = graph
        .vertex(vertex)
        .ok_or(AggregationError::MissingVertex { vertex })?;
    let owner = graph.owner(vertex)?;
    if vertex_ref.kind == NodeType::ComputeNic {
        return Ok((TierGroup::Endpoint, owner.kind));
    }
    Ok((
        owner
            .tier
            .map(TierGroup::Tier)
            .unwrap_or(TierGroup::Device(owner.kind as u8)),
        owner.kind,
    ))
}

/// Aggregate an engine's own statistics by placement (typed Rack, else the
/// owning device) over its exact execution window and domain.
pub fn aggregate_by_placement<SM>(
    engine: &SimEngine<SM>,
) -> Result<Vec<PlacementAggregate>, AggregationError>
where
    SM: PortStateMachine,
    SM::Stats: StatFields,
{
    aggregate_topology_by_placement(engine)
}

pub(crate) fn aggregate_topology_by_placement<SM, T>(
    engine: &SimEngine<SM, T>,
) -> Result<Vec<PlacementAggregate>, AggregationError>
where
    SM: PortStateMachine,
    SM::Stats: StatFields,
    T: PacketTopology + ?Sized,
{
    let scope = AggregateScope::of_topology_engine(engine)?;
    placement_aggregates(engine.graph(), &scope, engine.stats())
}

/// Aggregate caller-supplied statistics by placement, stating the graph
/// domain and no attested window.
pub fn aggregate_unattested_by_placement<T: StatFields>(
    graph: &FabricGraph,
    routing: RoutingMode,
    stats: &[T],
) -> Result<Vec<PlacementAggregate>, AggregationError> {
    placement_aggregates(graph, &AggregateScope::unattested(graph, routing)?, stats)
}

fn placement_aggregates<T: StatFields>(
    graph: &(impl PacketTopology + ?Sized),
    scope: &AggregateScope,
    stats: &[T],
) -> Result<Vec<PlacementAggregate>, AggregationError> {
    check_cardinality(graph, stats)?;
    let vertex_count = graph.num_vertices();

    let mut by_placement: HashMap<HierarchyNodeId, PlacementAggregate> = HashMap::new();
    for (vertex_index, stat) in stats.iter().enumerate() {
        let vertex = u32::try_from(vertex_index)
            .map_err(|_| AggregationError::GraphTooLarge { vertex_count })?;
        let placement = graph.owner(vertex)?.placement;
        let placement_id = placement.id;
        let agg = by_placement
            .entry(placement_id)
            .or_insert_with(|| PlacementAggregate {
                window: scope.window,
                domain: scope.domain.clone(),
                placement_id,
                placement_kind: placement.kind,
                placement_label: placement.label.to_string(),
                vertex_count: 0,
                total_packets_generated: 0,
                total_packets_blocked: 0,
                total_packets_forwarded: 0,
                total_packets_delivered: 0,
                total_packets_dropped: 0,
                total_packets_blackholed: 0,
                max_queue_depth: 0,
            });

        agg.vertex_count =
            agg.vertex_count
                .checked_add(1)
                .ok_or(AggregationError::AggregateOverflow {
                    placement: placement_id,
                    field: "vertex_count",
                })?;
        agg.total_packets_generated = agg
            .total_packets_generated
            .checked_add(stat.packets_generated())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_generated",
            })?;
        agg.total_packets_blocked = agg
            .total_packets_blocked
            .checked_add(stat.packets_blocked())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_blocked",
            })?;
        agg.total_packets_forwarded = agg
            .total_packets_forwarded
            .checked_add(stat.packets_forwarded())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_forwarded",
            })?;
        agg.total_packets_delivered = agg
            .total_packets_delivered
            .checked_add(stat.packets_delivered())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_delivered",
            })?;
        agg.total_packets_dropped = agg
            .total_packets_dropped
            .checked_add(stat.packets_dropped())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_dropped",
            })?;
        agg.total_packets_blackholed = agg
            .total_packets_blackholed
            .checked_add(stat.packets_blackholed())
            .ok_or(AggregationError::AggregateOverflow {
                placement: placement_id,
                field: "total_packets_blackholed",
            })?;
        agg.max_queue_depth = agg.max_queue_depth.max(stat.max_queue_depth());
    }

    let mut result: Vec<_> = by_placement.into_values().collect();
    result.sort_by_key(|a| a.placement_id);
    Ok(result)
}

/// Heatmap builder: normalizes a stat field to [0.0, 1.0] across all vertices.
pub struct HeatmapBuilder;

impl HeatmapBuilder {
    /// Build a heatmap from a stat extraction function.
    /// Returns per-vertex values in [0.0, 1.0].
    pub fn build<T, F>(stats: &[T], extract: F) -> Vec<f32>
    where
        F: Fn(&T) -> f64,
    {
        if stats.is_empty() {
            return Vec::new();
        }

        let values: Vec<f64> = stats.iter().map(&extract).collect();
        let max = values.iter().cloned().fold(0.0f64, f64::max);

        if max <= 0.0 {
            return vec![0.0; stats.len()];
        }

        values.iter().map(|&v| (v / max) as f32).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_graph::{
        EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType,
        ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, TopologyMetadata,
        VertexAttrs, VertexId,
    };
    use tempfile::TempDir;

    #[derive(Clone, Copy)]
    struct TestStat {
        forwarded: u64,
        dropped: u64,
        depth: u32,
    }

    impl StatFields for TestStat {
        fn packets_forwarded(&self) -> u64 {
            self.forwarded
        }

        fn packets_dropped(&self) -> u64 {
            self.dropped
        }

        fn packets_delivered(&self) -> u64 {
            0
        }

        fn packets_blackholed(&self) -> u64 {
            0
        }

        fn queue_depth_sum(&self) -> u64 {
            u64::from(self.depth)
        }

        fn queue_observations(&self) -> u64 {
            1
        }

        fn max_queue_depth(&self) -> u32 {
            self.depth
        }
    }

    fn scope(graph: &FabricGraph) -> AggregateScope {
        AggregateScope::unattested(graph, crate::engine::RoutingMode::FatTree)
            .expect("typed graph scope")
    }

    /// Leaf tier for a switch that owns LeafPort vertices: role-typed ports
    /// need a tiered owner (RT-ARCH-763).
    fn leaf_tier() -> Option<SwitchTierAssignment> {
        Some(SwitchTierAssignment {
            ordinal: 0,
            role: SwitchTierRole::Leaf,
            name: "leaf".into(),
        })
    }

    fn two_rack_graph(vertex_racks: &[&str]) -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("temp graph");
        let rack_a = HierarchyNodeId::from_stable_name("rack-a");
        let device_a = HierarchyNodeId::from_stable_name("device-a");
        let rack_b = HierarchyNodeId::from_stable_name("rack-b");
        let device_b = HierarchyNodeId::from_stable_name("device-b");
        let hierarchy = vec![
            HierarchyNodeSpec::new(rack_a, None, HierarchyKind::Rack, 0, 0, "rack-a"),
            HierarchyNodeSpec::new(
                device_a,
                Some(rack_a),
                HierarchyKind::Switch,
                0,
                1,
                "device-a",
            )
            .with_switch_tier(leaf_tier()),
            HierarchyNodeSpec::new(rack_b, None, HierarchyKind::Rack, 1, 2, "rack-b"),
            HierarchyNodeSpec::new(
                device_b,
                Some(rack_b),
                HierarchyKind::Switch,
                0,
                3,
                "device-b",
            )
            .with_switch_tier(leaf_tier()),
        ];
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "typed-rack-stats".into(),
                num_vertices: vertex_racks.len() as u64,
                estimated_edges: 0,
            },
        )
        .expect("graph builder");
        builder
            .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
            .expect("typed hierarchy");
        for (index, rack) in vertex_racks.iter().enumerate() {
            let parent = match *rack {
                "rack-a" => device_a,
                "rack-b" => device_b,
                unknown => panic!("unknown test rack {unknown}"),
            };
            let path = format!("opaque-port-{index}");
            builder
                .add_vertex(
                    VertexId::from_path(&path),
                    VertexAttrs::new(NodeType::LeafPort, path).with_parent_id(parent),
                )
                .expect("vertex");
        }
        builder.vertices_complete().expect("vertices complete");
        builder.finish().expect("finish graph");
        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    fn rackless_graph() -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("temp graph");
        let device = HierarchyNodeId::from_stable_name("rackless-device");
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "rackless-stats".into(),
                num_vertices: 1,
                estimated_edges: 0,
            },
        )
        .expect("graph builder");
        builder
            .set_typed_identity(
                vec![HierarchyNodeSpec::new(
                    device,
                    None,
                    HierarchyKind::Switch,
                    0,
                    0,
                    "rackless-device",
                )
                .with_switch_tier(leaf_tier())],
                ReachabilityScopeContract::Global,
            )
            .expect("typed hierarchy");
        builder
            .add_vertex(
                VertexId::from_path("rackless-port"),
                VertexAttrs::new(NodeType::LeafPort, "rackless-port").with_parent_id(device),
            )
            .expect("vertex");
        builder.vertices_complete().expect("vertices complete");
        builder.finish().expect("finish graph");
        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    #[test]
    fn placement_aggregation_uses_typed_racks_not_sixty_four_vertex_buckets() {
        let (graph, _dir) = two_rack_graph(&["rack-a", "rack-b", "rack-a", "rack-b", "rack-a"]);
        let stats = (1..=5)
            .map(|forwarded| TestStat {
                forwarded,
                dropped: 0,
                depth: 0,
            })
            .collect::<Vec<_>>();

        let aggregates =
            placement_aggregates(&graph, &scope(&graph), &stats).expect("typed rack aggregation");
        let mut counts = aggregates
            .iter()
            .map(|aggregate| aggregate.vertex_count)
            .collect::<Vec<_>>();
        counts.sort_unstable();

        assert_eq!(counts, vec![2, 3]);
        assert!(aggregates.iter().any(|aggregate| {
            aggregate.placement_id == HierarchyNodeId::from_stable_name("rack-a")
                && aggregate.placement_label == "rack-a"
        }));
        assert!(aggregates.iter().any(|aggregate| {
            aggregate.placement_id == HierarchyNodeId::from_stable_name("rack-b")
                && aggregate.placement_label == "rack-b"
        }));
    }

    #[test]
    fn placement_aggregation_is_invariant_to_vertex_order() {
        let (first, _first_dir) =
            two_rack_graph(&["rack-a", "rack-b", "rack-a", "rack-b", "rack-a"]);
        let (second, _second_dir) =
            two_rack_graph(&["rack-b", "rack-a", "rack-a", "rack-b", "rack-a"]);
        let first_stats = [1, 10, 2, 20, 3].map(|forwarded| TestStat {
            forwarded,
            dropped: 0,
            depth: 0,
        });
        let second_stats = [10, 1, 2, 20, 3].map(|forwarded| TestStat {
            forwarded,
            dropped: 0,
            depth: 0,
        });

        let project = |aggregates: Vec<PlacementAggregate>| {
            aggregates
                .into_iter()
                .map(|aggregate| {
                    (
                        aggregate.placement_id,
                        (aggregate.vertex_count, aggregate.total_packets_forwarded),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };

        assert_eq!(
            project(
                placement_aggregates(&first, &scope(&first), &first_stats)
                    .expect("first aggregation")
            ),
            project(
                placement_aggregates(&second, &scope(&second), &second_stats)
                    .expect("second aggregation")
            )
        );
    }

    #[test]
    fn placement_aggregation_falls_back_to_the_owning_device() {
        let (graph, _dir) = rackless_graph();
        let aggregates = placement_aggregates(
            &graph,
            &scope(&graph),
            &[TestStat {
                forwarded: 1,
                dropped: 0,
                depth: 0,
            }],
        )
        .expect("a rackless vertex aggregates under its owning device");

        assert_eq!(aggregates.len(), 1);
        assert_eq!(
            aggregates[0].placement_id,
            HierarchyNodeId::from_stable_name("rackless-device")
        );
        assert_eq!(aggregates[0].placement_kind, HierarchyKind::Switch);
        assert_eq!(aggregates[0].placement_label, "rackless-device");
        assert_eq!(aggregates[0].total_packets_forwarded, 1);
    }

    /// A Generic-role switch whose persisted tier is named `compute` (ports
    /// plus crossbar), a Leaf-tier switch named `edge`, an untiered switch
    /// and two compute NICs.
    fn tiered_graph() -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("temp graph");
        let generic = HierarchyNodeId::from_stable_name("generic-switch");
        let leaf = HierarchyNodeId::from_stable_name("tiered-leaf");
        let bare = HierarchyNodeId::from_stable_name("untiered-switch");
        let host = HierarchyNodeId::from_stable_name("host");
        let tier = |ordinal, role, name: &str| {
            Some(SwitchTierAssignment {
                ordinal,
                role,
                name: name.into(),
            })
        };
        let hierarchy = vec![
            HierarchyNodeSpec::new(generic, None, HierarchyKind::Switch, 0, 0, "generic-switch")
                .with_switch_tier(tier(0, SwitchTierRole::Generic, "compute")),
            HierarchyNodeSpec::new(leaf, None, HierarchyKind::Switch, 1, 1, "tiered-leaf")
                .with_switch_tier(tier(1, SwitchTierRole::Leaf, "edge")),
            HierarchyNodeSpec::new(bare, None, HierarchyKind::Switch, 2, 2, "untiered-switch"),
            HierarchyNodeSpec::new(host, None, HierarchyKind::Compute, 3, 3, "host"),
        ];
        let vertices = [
            ("host/nic0", NodeType::ComputeNic, host),
            ("host/nic1", NodeType::ComputeNic, host),
            ("generic/p0", NodeType::GenericPort, generic),
            ("generic#crossbar", NodeType::CrossbarPort, generic),
            ("leaf/p0", NodeType::LeafPort, leaf),
            ("bare/p0", NodeType::GenericPort, bare),
        ];
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "tiered-stats".into(),
                num_vertices: vertices.len() as u64,
                estimated_edges: 0,
            },
        )
        .expect("graph builder");
        builder
            .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
            .expect("typed hierarchy");
        for (path, node_type, owner) in vertices {
            builder
                .add_vertex(
                    VertexId::from_path(path),
                    VertexAttrs::new(node_type, path).with_parent_id(owner),
                )
                .expect("vertex");
        }
        builder.vertices_complete().expect("vertices complete");
        builder.finish().expect("finish graph");
        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    #[test]
    fn tier_groups_follow_persisted_switch_tiers() {
        let (graph, _dir) = tiered_graph();
        let stats = [1, 2, 10, 20, 100, 1000].map(|forwarded| TestStat {
            forwarded,
            dropped: 0,
            depth: 0,
        });
        let groups: Vec<(String, usize, u64)> = tier_aggregates(&graph, &scope(&graph), &stats)
            .expect("tier aggregation")
            .into_iter()
            .map(|tier| (tier.tier, tier.vertex_count, tier.total_packets_forwarded))
            .collect();
        // Groups carry the design's tier names; NodeType never names a group
        // (no `gpu`, `other` or `compute`-for-NICs).
        assert_eq!(
            groups,
            vec![
                ("endpoint".to_string(), 2, 3),
                ("tier:compute".to_string(), 2, 30),
                ("tier:edge".to_string(), 1, 100),
                ("device:switch".to_string(), 1, 1000),
            ]
        );
    }

    #[test]
    fn placement_aggregation_rejects_stats_cardinality_mismatch() {
        let (graph, _dir) = two_rack_graph(&["rack-a", "rack-b"]);
        let error = placement_aggregates::<TestStat>(&graph, &scope(&graph), &[])
            .expect_err("short stats array must fail closed");

        assert!(matches!(
            error,
            AggregationError::CardinalityMismatch {
                vertex_count: 2,
                stats_count: 0
            }
        ));
    }

    #[test]
    fn stats_ring_capacity_follows_the_memory_budget() {
        type Snapshot = [u64; 6];
        assert_eq!(std::mem::size_of::<Snapshot>(), 48);
        let mut ring = StatsCollector::<Snapshot>::for_memory_budget(10_000, 1 << 20);
        assert_eq!(ring.capacity(), 2);
        let stats = vec![[0u64; 6]; 10_000];
        for tick in 0..100 {
            ring.sample(tick, &stats);
        }
        assert_eq!(ring.count(), 2);
        assert_eq!(ring.get(0).map(|(tick, _)| tick), Some(98));
        assert_eq!(ring.latest().map(|(tick, _)| tick), Some(99));

        assert_eq!(
            StatsCollector::<Snapshot>::for_memory_budget(10_000, 100).capacity(),
            1,
            "one snapshot over budget still keeps one"
        );
        assert_eq!(
            StatsCollector::<Snapshot>::for_memory_budget(1, usize::MAX).capacity(),
            MAX_STATS_SNAPSHOTS
        );
        assert_eq!(
            StatsCollector::<Snapshot>::for_memory_budget(0, 1).capacity(),
            1
        );
        assert!(matches!(
            StatsCollector::<Snapshot>::try_new(2, 0),
            Err(StatsCollectorError::ZeroCapacity)
        ));
        assert!(ring.try_sample(100, &stats[..1]).is_err());
        assert_eq!(ring.latest().map(|(tick, _)| tick), Some(99));
    }

    #[test]
    fn stats_collector_rejects_zero_capacity() {
        let result = std::panic::catch_unwind(|| StatsCollector::<u64>::new(2, 0));
        assert!(result.is_err(), "zero capacity must fail at construction");
    }

    #[test]
    fn stats_collector_rejects_malformed_snapshot() {
        let mut collector = StatsCollector::<u64>::new(2, 2);
        collector.sample(0, &[10, 20]);
        for malformed in [&[30][..], &[30, 40, 50][..]] {
            let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                collector.sample(1, malformed);
            }));
            assert!(
                rejected.is_err(),
                "malformed snapshot must fail at admission"
            );
            assert_eq!(collector.count(), 1);
            assert_eq!(collector.latest(), Some((0, &[10, 20][..])));
            assert_eq!(collector.timeseries(1), vec![(0, 20)]);
        }
        collector.sample(2, &[50, 60]);
        assert_eq!(collector.timeseries(1), vec![(0, 20), (2, 60)]);
    }

    #[test]
    fn stats_collector_fallible_admission_preserves_ring_order() {
        assert!(matches!(
            StatsCollector::<u64>::try_new(2, 0),
            Err(StatsCollectorError::ZeroCapacity)
        ));
        let mut collector = StatsCollector::<u64>::try_new(2, 2).unwrap();
        collector.set_sample_interval(2);
        collector.try_maybe_sample(0, &[10, 20]).unwrap();
        collector.try_maybe_sample(1, &[30, 40]).unwrap();
        assert_eq!(collector.count(), 1);
        for (tick, values) in [(1, &[30][..]), (2, &[30, 40, 50][..])] {
            assert_eq!(
                collector.try_maybe_sample(tick, values),
                Err(StatsCollectorError::SnapshotCardinality {
                    expected: 2,
                    actual: values.len(),
                })
            );
            assert_eq!(collector.get(0), Some((0, &[10, 20][..])));
            assert_eq!(collector.count(), 1);
        }
        collector.try_sample(2, &[50, 60]).unwrap();
        collector.try_sample(4, &[70, 80]).unwrap();
        assert_eq!(collector.get(0), Some((2, &[50, 60][..])));
        assert_eq!(collector.get(1), Some((4, &[70, 80][..])));
        assert!(collector.get(2).is_none());
        assert_eq!(collector.timeseries(1), vec![(2, 60), (4, 80)]);
        assert!(collector.timeseries(2).is_empty());
        assert_eq!(collector.latest(), Some((4, &[70, 80][..])));
    }

    #[test]
    fn stats_collector_empty_population_and_capacity_one_are_valid() {
        let mut empty = StatsCollector::<u64>::try_new(0, 1).unwrap();
        empty.try_sample(0, &[]).unwrap();
        empty.try_sample(1, &[]).unwrap();
        assert_eq!(empty.latest(), Some((1, &[][..])));
        assert_eq!(empty.count(), 1);
        assert!(empty.timeseries(0).is_empty());

        let mut collector = StatsCollector::<u64>::try_new(1, 1).unwrap();
        collector.try_sample(0, &[1]).unwrap();
        assert!(collector.try_sample(1, &[]).is_err());
        assert_eq!(collector.latest(), Some((0, &[1][..])));
        collector.try_sample(2, &[3]).unwrap();
        assert_eq!(collector.get(0), Some((2, &[3][..])));
        assert_eq!(collector.timeseries(0), vec![(2, 3)]);
    }

    #[test]
    fn sparse_history_materializes_only_explicit_full_slices() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut collector = StatsCollector::<u64>::new(4, 2);
        let lookups = Arc::new(AtomicUsize::new(0));
        for (tick, base, override_row) in [(0, 100, (0, 90)), (10, 200, (1, 91))] {
            let lookups = Arc::clone(&lookups);
            collector.sample_sparse(
                tick,
                Arc::new(move |vertex| {
                    lookups.fetch_add(1, Ordering::Relaxed);
                    base + u64::from(vertex)
                }),
                BTreeMap::from([override_row]),
            );
        }

        let calls = || lookups.load(Ordering::Relaxed);
        assert_eq!(calls(), 0);
        assert!(collector.timeseries(4).is_empty());
        assert!(collector.get(2).is_none());
        assert_eq!(calls(), 0);
        assert_eq!(collector.timeseries(1), vec![(0, 101), (10, 91)]);
        assert_eq!(calls(), 1);
        assert_eq!(collector.latest(), Some((10, &[200, 91, 202, 203][..])));
        assert_eq!(calls(), 4);
        assert_eq!(collector.get(1), collector.latest());
        assert_eq!(calls(), 4);
        assert_eq!(collector.get(0), Some((0, &[90, 101, 102, 103][..])));
        assert_eq!(calls(), 7);
        assert_eq!(collector.timeseries(0), vec![(0, 90), (10, 200)]);
        assert_eq!(calls(), 7);
    }

    #[test]
    fn dense_and_sparse_history_share_ring_eviction_and_reset() {
        let mut collector = StatsCollector::<u64>::new(2, 2);
        let default = Arc::new(|vertex| 100 + u64::from(vertex));
        collector.set_sample_interval(3);
        assert!(collector.should_sample(0));
        assert!(!collector.should_sample(1));
        assert!(collector.should_sample(3));
        collector.sample_sparse(0, default.clone(), BTreeMap::from([(1, 99)]));
        collector.try_maybe_sample(1, &[10, 20]).unwrap();
        collector.try_maybe_sample(3, &[30, 31]).unwrap();
        assert_eq!(collector.timeseries(1), vec![(0, 99), (3, 31)]);
        let dense_slot = collector.latest().unwrap().1.as_ptr();

        collector.sample(6, &[60, 61]);
        assert_eq!(Arc::strong_count(&default), 1);
        collector.sample(9, &[90, 91]);
        assert_eq!(collector.latest().unwrap().1.as_ptr(), dense_slot);
        assert_eq!(collector.timeseries(1), vec![(6, 61), (9, 91)]);
        collector.sample_sparse(12, default.clone(), BTreeMap::new());
        assert_eq!(collector.get(0), Some((9, &[90, 91][..])));
        assert_eq!(collector.get(1), Some((12, &[100, 101][..])));
        assert_eq!(collector.timeseries(1), vec![(9, 91), (12, 101)]);

        collector.clear();
        assert_eq!(Arc::strong_count(&default), 1);
        assert_eq!(collector.count(), 0);
        assert_eq!(collector.capacity(), 2);
        assert!(collector.latest().is_none());
        assert!(collector.get(0).is_none());
        assert!(collector.timeseries(0).is_empty());
        assert!(!collector.should_sample(13));
        collector.sample_sparse(15, default, BTreeMap::new());
        assert_eq!(collector.timeseries(0), vec![(15, 100)]);
    }

    #[test]
    fn test_stats_collector_basic() {
        let mut collector: StatsCollector<u64> = StatsCollector::new(4, 10);
        assert_eq!(collector.count(), 0);
        assert!(collector.latest().is_none());

        collector.sample(0, &[10, 20, 30, 40]);
        assert_eq!(collector.count(), 1);
        let (tick, snap) = collector.latest().unwrap();
        assert_eq!(tick, 0);
        assert_eq!(snap, &[10, 20, 30, 40]);
    }

    #[test]
    fn test_stats_collector_ring_buffer() {
        let mut collector: StatsCollector<u32> = StatsCollector::new(2, 3);

        collector.sample(0, &[1, 2]);
        collector.sample(10, &[3, 4]);
        collector.sample(20, &[5, 6]);
        assert_eq!(collector.count(), 3);

        // Add one more — should overwrite oldest
        collector.sample(30, &[7, 8]);
        assert_eq!(collector.count(), 3);

        let (tick, _) = collector.latest().unwrap();
        assert_eq!(tick, 30);
    }

    #[test]
    fn test_stats_collector_timeseries() {
        let mut collector: StatsCollector<u32> = StatsCollector::new(2, 10);
        collector.sample(0, &[10, 20]);
        collector.sample(10, &[30, 40]);
        collector.sample(20, &[50, 60]);

        let ts = collector.timeseries(0);
        assert_eq!(ts.len(), 3);
        assert_eq!(ts[0], (0, 10));
        assert_eq!(ts[1], (10, 30));
        assert_eq!(ts[2], (20, 50));
    }

    #[test]
    fn test_heatmap_builder() {
        let stats = vec![0.0, 5.0, 10.0, 2.5];
        let heatmap = HeatmapBuilder::build(&stats, |&v| v);
        assert_eq!(heatmap.len(), 4);
        assert!((heatmap[0] - 0.0).abs() < 0.001);
        assert!((heatmap[1] - 0.5).abs() < 0.001);
        assert!((heatmap[2] - 1.0).abs() < 0.001);
        assert!((heatmap[3] - 0.25).abs() < 0.001);
    }

    #[test]
    fn test_heatmap_builder_zeros() {
        let stats = vec![0.0, 0.0, 0.0];
        let heatmap = HeatmapBuilder::build(&stats, |&v| v);
        assert!(heatmap.iter().all(|&v| v == 0.0));
    }
}
