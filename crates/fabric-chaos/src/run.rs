//! Reproducible chaos runs (RT-ARCH-054 / RT-PRD-SIM-001).
//!
//! A run binds a checked GraphIR digest, a scenario, a seed policy, a timing
//! policy, one aggregation window and one reachability domain. [`execute`]
//! performs one execution of a declared run; [`decide`] is the independent
//! reproducibility decision over an execution and its replay. Both refine
//! `formal/tla/SimulationTransition.tla`; `formal/tla/check_simulation_refinement.py`
//! checks engine traces against that spec.

use std::collections::BTreeSet;
use std::time::Instant;

use anyhow::{bail, Context};
use fabric_model::FabricDef;
use serde::{Deserialize, Serialize};

use crate::config::{ChaosConfig, TechnicianConfig};
use crate::engine::ChaosEngine;
use crate::stats::ReconSnapshot;
use crate::technician::TechnicianEvent;

/// Where the run's randomness comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SeedPolicy {
    /// A declared seed; executions of the same policy draw the same sequence.
    Explicit(u64),
    /// Fresh operating-system entropy per execution; never reproducible.
    Unseeded,
}

/// How execution time advances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimingPolicy {
    /// Exactly the ticks `1..=horizon` are executed.
    FixedStep,
    /// A host advances one tick per elapsed `tick_micros` of wall-clock time
    /// until `horizon * tick_micros` has elapsed. The executed schedule
    /// depends on the clock, so such runs are never reproducible evidence.
    WallClock { tick_micros: u64 },
}

/// How a run record's events identify their physical targets.
///
/// [`execute`] only produces `TypedPersisted` records. `PathReconstructed`
/// exists so [`decide`] can judge a record produced elsewhere that declares
/// identities rebuilt from endpoint port paths (`path:<src>|<dst>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IdentityPolicy {
    /// The persisted connection identity of the checked GraphIR
    /// (`ConnectionDef::canonical_cable_identity`).
    TypedPersisted,
    PathReconstructed,
}

/// Whether a run record's aggregates state their window and domain.
///
/// [`execute`] only produces `WindowAndDomain` records; `Unlabelled` exists so
/// [`decide`] can judge a record produced elsewhere without those labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AggregationPolicy {
    WindowAndDomain,
    Unlabelled,
}

pub use crate::stats::{DomainKind, DomainLens, RunDomain, TickWindow};

/// A declared run, before binding to a checked GraphIR.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChaosRunPolicy {
    pub scenario: String,
    pub chaos: ChaosConfig,
    pub technician: TechnicianConfig,
    pub seed: SeedPolicy,
    pub timing: TimingPolicy,
    /// Last tick of a fixed-step execution; the window must end by `horizon + 1`.
    pub horizon: u64,
    pub window: TickWindow,
    pub claim_reproducible: bool,
}

/// The run manifest each execution records: the policy bound to its GraphIR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunManifest {
    /// The typed FabricDef identity (`computwin.fabric-def-digest.v1:sha256:<hex>`).
    pub graph_digest: String,
    pub scenario: String,
    pub seed: SeedPolicy,
    pub timing: TimingPolicy,
    pub identity: IdentityPolicy,
    pub aggregation: AggregationPolicy,
    pub horizon: u64,
    pub window: TickWindow,
    pub domain: RunDomain,
    pub claim_reproducible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecordedEventKind {
    Failure,
}

/// One injected failure with the identities of every physical target it hit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedEvent {
    pub tick: u64,
    pub kind: RecordedEventKind,
    /// Per target: its cable identity (`None` when it has no persisted
    /// identity), followed by its transceiver identity for transceiver events.
    pub identities: Vec<Option<String>>,
    /// The engine's event payload.
    pub detail: serde_json::Value,
}

/// Statistics over one window of one execution. [`execute`] always states
/// the window and domain; they are optional only so [`decide`] can reject a
/// record from elsewhere that omits them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowAggregate {
    pub window: Option<TickWindow>,
    pub domain: Option<RunDomain>,
    pub graph_digest: String,
    /// Failure events with a tick inside the window.
    pub failures: u64,
    pub tickets_opened: u64,
    pub repairs_completed: u64,
    pub repairs_botched: u64,
    /// Reconciliation snapshot of the last tick inside the window; it states
    /// its own one-tick window and the reconciliation domain.
    pub closing_snapshot: Option<ReconSnapshot>,
}

/// One execution of a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChaosRunRecord {
    pub policy: RunManifest,
    /// The ticks actually executed, `[1, last + 1)`.
    pub executed: TickWindow,
    pub events: Vec<RecordedEvent>,
    pub aggregate: WindowAggregate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Accepted,
    Rejected,
}

/// Elapsed wall-clock time source for [`TimingPolicy::WallClock`] runs.
pub trait RunClock {
    fn elapsed_micros(&mut self) -> u64;
}

/// The host's monotonic clock.
pub struct SystemClock(Instant);

impl SystemClock {
    pub fn start() -> Self {
        Self(Instant::now())
    }
}

impl RunClock for SystemClock {
    fn elapsed_micros(&mut self) -> u64 {
        u64::try_from(self.0.elapsed().as_micros()).unwrap_or(u64::MAX)
    }
}

impl<F: FnMut() -> u64> RunClock for F {
    fn elapsed_micros(&mut self) -> u64 {
        self()
    }
}

/// Bind a policy to the checked GraphIR it runs over.
pub fn manifest(desired: &FabricDef, policy: &ChaosRunPolicy) -> anyhow::Result<RunManifest> {
    Ok(RunManifest {
        graph_digest: fabric_trust::fabric_def_identity(desired)
            .context("FabricDef identity")?
            .to_string(),
        scenario: policy.scenario.clone(),
        seed: policy.seed,
        timing: policy.timing,
        identity: IdentityPolicy::TypedPersisted,
        aggregation: AggregationPolicy::WindowAndDomain,
        horizon: policy.horizon,
        window: policy.window,
        domain: RunDomain::of(desired),
        claim_reproducible: policy.claim_reproducible,
    })
}

/// Execute one run of `policy` over `desired`. `clock` is consulted only by
/// wall-clock timing.
pub fn execute(
    desired: &FabricDef,
    policy: &ChaosRunPolicy,
    clock: &mut dyn RunClock,
) -> anyhow::Result<ChaosRunRecord> {
    let manifest = manifest(desired, policy)?;
    if policy.window.stop > policy.horizon.saturating_add(1) {
        bail!(
            "window [{}, {}) extends past the run horizon {}",
            policy.window.start,
            policy.window.stop,
            policy.horizon
        );
    }
    let seed = match policy.seed {
        SeedPolicy::Explicit(seed) => seed,
        SeedPolicy::Unseeded => rand::random(),
    };
    let mut engine = ChaosEngine::new(
        desired.clone(),
        policy.chaos.clone(),
        policy.technician.clone(),
        seed,
    )?;
    let window = policy.window;
    let mut events = Vec::new();
    let mut tickets_opened = 0u64;
    let mut repairs_completed = 0u64;
    let mut repairs_botched = 0u64;
    let mut closing_snapshot = None;
    let mut step = |engine: &mut ChaosEngine| -> anyhow::Result<()> {
        let result = engine.tick();
        for (event, targets) in result.chaos_events.iter().zip(&result.chaos_event_targets) {
            let identities = targets
                .iter()
                .flat_map(|target| {
                    let mut ids = vec![target.cable_identity.clone()];
                    if let Some(transceiver) = &target.transceiver_id {
                        ids.push(Some(transceiver.clone()));
                    }
                    ids
                })
                .collect();
            events.push(RecordedEvent {
                tick: result.tick,
                kind: RecordedEventKind::Failure,
                identities,
                detail: serde_json::to_value(event)?,
            });
        }
        if window.contains(result.tick) {
            tickets_opened += result.new_tickets.len() as u64;
            for event in &result.technician_events {
                match event {
                    TechnicianEvent::RepairCompleted { .. } => repairs_completed += 1,
                    TechnicianEvent::RepairBotched { .. } => repairs_botched += 1,
                    _ => {}
                }
            }
            if let Some(snapshot) = &result.snapshot {
                closing_snapshot = Some(snapshot.clone());
            }
        }
        Ok(())
    };
    match policy.timing {
        TimingPolicy::FixedStep => {
            while engine.current_tick() < policy.horizon {
                step(&mut engine)?;
            }
        }
        TimingPolicy::WallClock { tick_micros } => {
            if tick_micros == 0 {
                bail!("wall-clock timing needs a positive tick period");
            }
            let budget = policy.horizon.saturating_mul(tick_micros);
            loop {
                let elapsed = clock.elapsed_micros();
                let due = elapsed / tick_micros;
                while engine.current_tick() < due {
                    step(&mut engine)?;
                }
                if elapsed >= budget {
                    break;
                }
            }
        }
    }
    let executed = TickWindow {
        start: 1,
        stop: engine.current_tick() + 1,
    };
    let failures = events.iter().filter(|e| window.contains(e.tick)).count() as u64;
    let domain = &manifest.domain;
    let aggregate = WindowAggregate {
        window: Some(window),
        domain: Some(domain.clone()),
        graph_digest: manifest.graph_digest.clone(),
        failures,
        tickets_opened,
        repairs_completed,
        repairs_botched,
        closing_snapshot,
    };
    Ok(ChaosRunRecord {
        policy: manifest,
        executed,
        events,
        aggregate,
    })
}

/// Every persisted identity an event may name: desired connections and
/// declared transceivers of the checked GraphIR.
fn persisted_identities(desired: &FabricDef) -> BTreeSet<String> {
    desired
        .connections
        .iter()
        .map(|connection| connection.canonical_cable_identity())
        .chain(desired.transceivers.iter().map(|t| t.id.clone()))
        .collect()
}

fn typed_events(desired: &FabricDef, record: &ChaosRunRecord) -> bool {
    let persisted = persisted_identities(desired);
    record.events.iter().all(|event| {
        !event.identities.is_empty()
            && event
                .identities
                .iter()
                .all(|identity| identity.as_ref().is_some_and(|id| persisted.contains(id)))
    })
}

fn labelled_aggregate(digest: &str, record: &ChaosRunRecord) -> bool {
    record.aggregate.window == Some(record.policy.window)
        && record.aggregate.domain.as_ref() == Some(&record.policy.domain)
        && record.aggregate.graph_digest == digest
}

/// The independent reproducibility decision. A run that claims
/// reproducibility is accepted only when it is explicitly seeded, uses
/// fixed-step timing, is bound to the checked GraphIR, both executions carry
/// typed persisted identities and labelled aggregates, and the replay produced
/// identical events and statistics.
pub fn decide(
    desired: &FabricDef,
    first: &ChaosRunRecord,
    replay: &ChaosRunRecord,
) -> anyhow::Result<Verdict> {
    let digest = fabric_trust::fabric_def_identity(desired)
        .context("FabricDef identity")?
        .to_string();
    let reproducible = first.policy.claim_reproducible
        && first.policy == replay.policy
        && first.policy.domain == RunDomain::of(desired)
        && matches!(first.policy.seed, SeedPolicy::Explicit(_))
        && first.policy.timing == TimingPolicy::FixedStep
        && first.policy.graph_digest == digest
        && typed_events(desired, first)
        && typed_events(desired, replay)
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
