//! Reproducible packet-simulation runs (RT-ARCH-054 / RT-PRD-SIM-001).
//!
//! A run binds the checked GraphIR artifact digest, an incast scenario, the
//! routing mode, fixed-step timing, one statistics window and the persisted
//! reachability domain. The packet engine draws no randomness, so the run's
//! randomness policy is `none-drawn`. [`execute`] performs one execution;
//! [`decide`] is the independent reproducibility decision over an execution
//! and its replay. Both refine `formal/tla/SimulationTransition.tla`;
//! `formal/tla/check_simulation_refinement.py` checks engine traces against it.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{bail, Context};
use fabric_graph::FabricGraph;
use serde::{Deserialize, Serialize};

use crate::engine::{RoutingMode, SimEngine};
use crate::machines::UnifiedSm;
use crate::scenarios::IncastScenario;
use crate::stats::{aggregate_by_placement, vertex_placement, AggregateScope, AggregationError};
pub use crate::stats::{PacketDomain, Routing, TickWindow};

/// How a run record's observations identify their placement.
///
/// [`execute`] only produces `TypedPersisted` records. `PathReconstructed`
/// exists so [`decide`] can judge a record produced elsewhere that keys placements
/// by their display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdentityPolicy {
    /// The persisted typed hierarchy identity (`hierarchy:<id>`).
    TypedPersisted,
    PathReconstructed,
}

/// Whether a run record's aggregate states its window and domain.
///
/// [`execute`] only produces `WindowAndDomain` records; `Unlabelled` exists so
/// [`decide`] can judge a record produced elsewhere without those labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AggregationPolicy {
    WindowAndDomain,
    Unlabelled,
}

/// A declared packet run.
#[derive(Debug, Clone)]
pub struct PacketRunPolicy {
    pub scenario_name: String,
    pub scenario: IncastScenario,
    pub routing: RoutingMode,
    /// Transitions executed: ticks `0..horizon`.
    pub horizon: u64,
    pub window: TickWindow,
    pub claim_reproducible: bool,
}

/// The run manifest each execution records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacketRunManifest {
    pub graph_digest: String,
    pub scenario: String,
    /// Always `none-drawn`: no transition consumes randomness.
    pub randomness: String,
    /// Always `fixed-step`.
    pub timing: String,
    pub identity: IdentityPolicy,
    pub aggregation: AggregationPolicy,
    pub horizon: u64,
    pub window: TickWindow,
    pub domain: PacketDomain,
    pub claim_reproducible: bool,
}

/// Counters of one placement (typed Rack, else owning device) over the
/// statistics window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementWindowCounters {
    pub vertex_count: usize,
    pub packets_generated: u64,
    pub packets_blocked: u64,
    pub packets_forwarded: u64,
    pub packets_delivered: u64,
    pub packets_dropped: u64,
    pub packets_blackholed: u64,
    pub max_queue_depth: u32,
}

/// One placement's observation: a `failure` when it dropped packets in the
/// window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementObservation {
    pub tick: u64,
    pub kind: String,
    pub identities: Vec<Option<String>>,
    pub detail: PlacementWindowCounters,
}

/// The run's window aggregate. [`execute`] always states the window and
/// domain; they are optional only so [`decide`] can reject a record from
/// elsewhere that omits them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacketWindowAggregate {
    pub window: Option<TickWindow>,
    pub domain: Option<PacketDomain>,
    pub graph_digest: String,
    /// Placements that dropped packets inside the window.
    pub failures: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacketRunRecord {
    pub policy: PacketRunManifest,
    pub executed: TickWindow,
    pub events: Vec<PlacementObservation>,
    pub aggregate: PacketWindowAggregate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Accepted,
    Rejected,
}

/// The persisted typed identity of a hierarchy node, as recorded in traces.
pub fn hierarchy_identity(id: fabric_graph::HierarchyNodeId) -> String {
    format!("hierarchy:{:016x}", id.raw())
}

pub fn manifest(
    graph: &FabricGraph,
    policy: &PacketRunPolicy,
) -> anyhow::Result<PacketRunManifest> {
    Ok(PacketRunManifest {
        graph_digest: fabric_trust::graph_artifact_digest(graph)
            .context("checked GraphIR artifact digest")?,
        scenario: policy.scenario_name.clone(),
        randomness: "none-drawn".to_string(),
        timing: "fixed-step".to_string(),
        identity: IdentityPolicy::TypedPersisted,
        aggregation: AggregationPolicy::WindowAndDomain,
        horizon: policy.horizon,
        window: policy.window,
        domain: PacketDomain::of(graph, policy.routing)?,
        claim_reproducible: policy.claim_reproducible,
    })
}

/// Execute one run: warm up to `window.start`, reset statistics, run to
/// `window.stop`, aggregate by placement, then finish the horizon.
pub fn execute(
    graph: Arc<FabricGraph>,
    policy: &PacketRunPolicy,
) -> anyhow::Result<PacketRunRecord> {
    let manifest = manifest(&graph, policy)?;
    let window = policy.window;
    if window.start >= window.stop || window.stop > policy.horizon {
        bail!(
            "window [{}, {}) must be non-empty and end by the horizon {}",
            window.start,
            window.stop,
            policy.horizon
        );
    }
    let mut engine = SimEngine::new(Arc::clone(&graph), UnifiedSm::new(), policy.routing)?;
    policy.scenario.configure(&mut engine)?;
    engine.run(window.start);
    engine.reset_statistics();
    engine.run(window.stop - window.start);
    let scope = AggregateScope::of_engine(&engine)?;
    let observed = scope.window().ok_or(AggregationError::UnattestedWindow)?;
    let placements = aggregate_by_placement(&engine)?;
    engine.run(policy.horizon - window.stop);

    let mut events = Vec::with_capacity(placements.len());
    for placement in &placements {
        let identity = hierarchy_identity(placement.placement_id);
        events.push(PlacementObservation {
            tick: observed.start,
            kind: if placement.total_packets_dropped > 0 {
                "failure"
            } else {
                "observation"
            }
            .to_string(),
            identities: vec![Some(identity)],
            detail: PlacementWindowCounters {
                vertex_count: placement.vertex_count,
                packets_generated: placement.total_packets_generated,
                packets_blocked: placement.total_packets_blocked,
                packets_forwarded: placement.total_packets_forwarded,
                packets_delivered: placement.total_packets_delivered,
                packets_dropped: placement.total_packets_dropped,
                packets_blackholed: placement.total_packets_blackholed,
                max_queue_depth: placement.max_queue_depth,
            },
        });
    }
    let failures = events.iter().filter(|e| e.kind == "failure").count() as u64;
    let aggregate = PacketWindowAggregate {
        window: Some(placement_window(&placements, observed)?),
        domain: Some(manifest.domain.clone()),
        graph_digest: manifest.graph_digest.clone(),
        failures,
    };
    Ok(PacketRunRecord {
        policy: manifest,
        executed: TickWindow {
            start: 0,
            stop: engine.tick(),
        },
        events,
        aggregate,
    })
}

/// The window every placement aggregate states (all share the engine scope).
fn placement_window(
    placements: &[crate::stats::PlacementAggregate],
    observed: TickWindow,
) -> Result<TickWindow, AggregationError> {
    placements.first().map_or(Ok(observed), |placement| {
        placement.window.ok_or(AggregationError::UnattestedWindow)
    })
}

/// Persisted identities of every vertex's placement.
fn persisted_placements(graph: &FabricGraph) -> anyhow::Result<BTreeSet<String>> {
    let mut placements = BTreeSet::new();
    for vertex in 0..graph.num_vertices() as u32 {
        placements.insert(hierarchy_identity(vertex_placement(graph, vertex)?.id()));
    }
    Ok(placements)
}

fn typed_events(placements: &BTreeSet<String>, record: &PacketRunRecord) -> bool {
    record.events.iter().all(|event| {
        !event.identities.is_empty()
            && event
                .identities
                .iter()
                .all(|identity| identity.as_ref().is_some_and(|id| placements.contains(id)))
    })
}

/// The manifest's domain is exactly the graph's population and persisted scope.
fn domain_of_graph(graph: &FabricGraph, domain: &PacketDomain) -> anyhow::Result<bool> {
    let routing = match domain.routing {
        Routing::FatTree => RoutingMode::FatTree,
        Routing::ShortestPath => RoutingMode::ShortestPath,
    };
    Ok(PacketDomain::of(graph, routing)? == *domain)
}

fn labelled_aggregate(digest: &str, record: &PacketRunRecord) -> bool {
    record.aggregate.window == Some(record.policy.window)
        && record.aggregate.domain.as_ref() == Some(&record.policy.domain)
        && record.aggregate.graph_digest == digest
}

/// The independent reproducibility decision for packet runs.
pub fn decide(
    graph: &FabricGraph,
    first: &PacketRunRecord,
    replay: &PacketRunRecord,
) -> anyhow::Result<Verdict> {
    let digest =
        fabric_trust::graph_artifact_digest(graph).context("checked GraphIR artifact digest")?;
    let placements = persisted_placements(graph)?;
    let reproducible = first.policy.claim_reproducible
        && first.policy == replay.policy
        && domain_of_graph(graph, &first.policy.domain)?
        && first.policy.randomness == "none-drawn"
        && first.policy.timing == "fixed-step"
        && first.policy.graph_digest == digest
        && typed_events(&placements, first)
        && typed_events(&placements, replay)
        && labelled_aggregate(&digest, first)
        && labelled_aggregate(&digest, replay)
        && first.events == replay.events
        && first.aggregate == replay.aggregate;
    let verdict = if reproducible {
        Verdict::Accepted
    } else {
        Verdict::Rejected
    };
    Ok(verdict)
}
