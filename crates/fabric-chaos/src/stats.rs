use anyhow::bail;
use fabric_model::FabricDef;
use serde::{Deserialize, Serialize};

/// Half-open interval `[start, stop)` of engine ticks. Ticks are numbered from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickWindow {
    pub start: u64,
    pub stop: u64,
}

impl TickWindow {
    pub fn new(start: u64, stop: u64) -> anyhow::Result<Self> {
        if start == 0 || start >= stop {
            bail!("tick window [{start}, {stop}) must be non-empty and start at tick 1 or later");
        }
        Ok(Self { start, stop })
    }

    pub fn contains(&self, tick: u64) -> bool {
        let window = self;
        window.start <= tick && tick < window.stop
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DomainKind {
    /// Every desired connection of the checked GraphIR, reconciled with
    /// `ReconcileLinkScope::All`: links between declared NVLink terminals are
    /// included, whatever their cable medium.
    WholeDesiredFabric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DomainLens {
    /// Reconciliation compares observed state against desired links only.
    DesiredOnly,
}

/// The exact reachability domain an aggregate is computed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDomain {
    pub kind: DomainKind,
    pub lens: DomainLens,
    pub desired_links: usize,
}

impl RunDomain {
    /// The domain [`crate::ChaosEngine`] reconciles: all desired links, desired-only lens.
    pub fn of(desired: &FabricDef) -> Self {
        Self {
            kind: DomainKind::WholeDesiredFabric,
            lens: DomainLens::DesiredOnly,
            desired_links: desired.connections.len(),
        }
    }
}

/// Reconciliation counts observed at the close of one engine tick.
///
/// Every snapshot states its exact window (the single tick it closes,
/// `[tick, tick + 1)`) and the reconciliation domain its counts cover.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReconSnapshot {
    pub window: TickWindow,
    pub domain: RunDomain,
    pub matched: usize,
    pub missing: usize,
    pub unexpected: usize,
    pub conflicts: usize,
    pub stale: usize,
    pub total_desired: usize,
    pub total_observed: usize,
    pub open_tickets: usize,
    pub health_pct: f64,
}

impl ReconSnapshot {
    /// Compute health percentage: matched / total_desired * 100.
    pub fn compute_health(matched: usize, total_desired: usize) -> f64 {
        if total_desired == 0 {
            100.0
        } else {
            (matched as f64 / total_desired as f64) * 100.0
        }
    }
}

/// Time-series of reconciliation snapshots for charting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StatsHistory {
    snapshots: Vec<ReconSnapshot>,
}

impl StatsHistory {
    pub fn new() -> Self {
        Self {
            snapshots: Vec::new(),
        }
    }

    pub fn push(&mut self, snapshot: ReconSnapshot) {
        self.snapshots.push(snapshot);
    }

    pub fn all(&self) -> &[ReconSnapshot] {
        &self.snapshots
    }

    /// Get snapshots since a given tick.
    pub fn since(&self, since_tick: u64) -> &[ReconSnapshot] {
        let start = self
            .snapshots
            .partition_point(|s| s.window.start < since_tick);
        &self.snapshots[start..]
    }

    pub fn latest(&self) -> Option<&ReconSnapshot> {
        self.snapshots.last()
    }

    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }
}
