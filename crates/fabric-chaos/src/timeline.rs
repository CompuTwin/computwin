use serde::{Deserialize, Serialize};

use crate::events::ChaosEvent;
use crate::technician::TechnicianEvent;

/// What kind of event occurred.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TimelineEventKind {
    /// A chaos event was injected.
    Chaos(ChaosEvent),
    /// A ticket was created.
    TicketCreated { ticket_id: u64, description: String },
    /// A technician event occurred.
    Technician(TechnicianEvent),
    /// Reconciliation detected new diffs.
    ReconAlert {
        missing: usize,
        unexpected: usize,
        conflicts: usize,
    },
}

impl TimelineEventKind {
    pub fn category(&self) -> &'static str {
        match self {
            TimelineEventKind::Chaos(_) => "chaos",
            TimelineEventKind::TicketCreated { .. } => "ticket",
            TimelineEventKind::Technician(_) => "technician",
            TimelineEventKind::ReconAlert { .. } => "recon",
        }
    }

    pub fn severity(&self) -> &'static str {
        match self {
            TimelineEventKind::Chaos(ChaosEvent::BundleDamage { .. }) => "critical",
            TimelineEventKind::Chaos(ChaosEvent::TransceiverFlap { .. }) => "warning",
            TimelineEventKind::Chaos(_) => "warning",
            TimelineEventKind::TicketCreated { .. } => "info",
            TimelineEventKind::Technician(TechnicianEvent::RepairBotched { .. }) => "error",
            TimelineEventKind::Technician(TechnicianEvent::RepairCompleted { .. }) => "success",
            TimelineEventKind::Technician(_) => "info",
            TimelineEventKind::ReconAlert { missing, .. } if *missing > 5 => "critical",
            TimelineEventKind::ReconAlert { .. } => "warning",
        }
    }
}

/// A single entry in the simulation timeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub tick: u64,
    pub kind: TimelineEventKind,
    pub message: String,
}

/// Append-only event log for the simulation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimTimeline {
    entries: Vec<TimelineEntry>,
}

impl SimTimeline {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn push(&mut self, tick: u64, kind: TimelineEventKind, message: String) {
        self.entries.push(TimelineEntry {
            tick,
            kind,
            message,
        });
    }

    /// Get entries since a given tick, with optional limit.
    pub fn since(&self, since_tick: u64, limit: usize) -> &[TimelineEntry] {
        let start = self.entries.partition_point(|e| e.tick < since_tick);
        let end = (start + limit).min(self.entries.len());
        &self.entries[start..end]
    }

    /// Get the N most recent entries.
    pub fn recent(&self, n: usize) -> &[TimelineEntry] {
        let start = self.entries.len().saturating_sub(n);
        &self.entries[start..]
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn all(&self) -> &[TimelineEntry] {
        &self.entries
    }
}

impl Default for SimTimeline {
    fn default() -> Self {
        Self::new()
    }
}
