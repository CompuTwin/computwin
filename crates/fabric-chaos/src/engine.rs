use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use fabric_model::FabricDef;
use fabric_reconcile::{
    canonical_link_key, fabric_to_observed, Diff, Evidence, EvidenceKind, IncrementalReconcile,
    Lens, LinkKey, ObservedLink, ObservedTopology, ReconcileLinkScope, ReconcileOptions,
};

use crate::config::{ChaosConfig, TechnicianConfig};
use crate::events::{select_event_type, ChaosEvent, EventTarget};
use crate::mutator;
use crate::stats::{ReconSnapshot, RunDomain, StatsHistory, TickWindow};
use crate::technician::{TechnicianEvent, TechnicianModel};
use crate::ticket::{RepairData, TicketAction, TicketQueue};
use crate::timeline::{SimTimeline, TimelineEventKind};

/// Origin of the simulated clock (RT-ARCH-756).
pub const SIM_EPOCH: DateTime<Utc> = DateTime::<Utc>::UNIX_EPOCH;

/// Simulated seconds per tick.
pub const SIM_TICK_SECONDS: i64 = 1;

fn sim_evidence(source: &str, kind: EvidenceKind, at: DateTime<Utc>) -> Evidence {
    Evidence {
        source: source.to_string(),
        kind,
        last_seen: at,
        confidence: 1.0,
    }
}

fn canonical_pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// The core chaos simulation engine.
///
/// Does NOT manage its own timer — the host calls `tick()` at the desired rate.
///
/// An engine is always constructed from an explicit seed. It serializes for
/// inspection but cannot be deserialized: its RNG state is not persisted, so a
/// restored engine could only continue from an invented seed.
#[derive(Clone, Serialize)]
pub struct ChaosEngine {
    /// Immutable desired state (the design).
    desired: FabricDef,
    /// Mutable observed state (mutated by chaos, repaired by technician).
    observed: ObservedTopology,
    /// Current simulation tick.
    tick: u64,
    /// Chaos monkey configuration.
    pub chaos_config: ChaosConfig,
    /// Ticket queue.
    pub tickets: TicketQueue,
    /// Simulated technician.
    pub technician: TechnicianModel,
    /// Event timeline.
    pub timeline: SimTimeline,
    /// Reconciliation stats history.
    pub stats_history: StatsHistory,
    /// The explicit seed of `rng`.
    seed: u64,
    /// Seeded RNG for deterministic simulation.
    #[serde(skip)]
    rng: StdRng,
    /// Cached desired-as-observed topology for link lookups.
    /// Computed once on construction since desired state is immutable.
    desired_as_observed: ObservedTopology,
    /// Canonical endpoint pair of each desired link (first occurrence) to
    /// its index in `desired_as_observed.links`: the designed link a repair
    /// restores.
    #[serde(skip)]
    desired_link_index: HashMap<(String, String), usize>,
    /// Persisted design inventory (transceivers, bundles, spare PortDefs)
    /// every chaos event resolves its targets against.
    #[serde(skip)]
    design_inventory: mutator::DesignInventory,
    /// The reconciliation domain every snapshot covers.
    domain: RunDomain,
    /// Initial link count for health calculation.
    initial_link_count: usize,
    /// Designed cables that a wrong-cable event re-plugged into undesigned
    /// ports, keyed by the exact observed endpoints they now occupy. A later
    /// event on that observed link still names the same persisted cable.
    relocated_cables: Vec<RelocatedCable>,
    /// Per-key reconciliation of `observed`, refreshed for touched keys.
    #[serde(skip)]
    reconcile: IncrementalReconcile,
    /// Canonical keys edited (or whose ticket resolved) since the last
    /// reconciliation.
    #[serde(skip)]
    pending: BTreeSet<LinkKey>,
}

/// Reconciliation policy of a chaos run.
fn reconcile_options() -> ReconcileOptions {
    ReconcileOptions {
        lens: Lens::DesiredOnly,
        stale_days: 90,
    }
}

/// Canonical key of the incident a diff reports.
fn diff_key(diff: &Diff) -> LinkKey {
    match diff {
        Diff::Missing {
            desired_src,
            desired_dst,
            ..
        }
        | Diff::Conflict {
            desired_src,
            desired_dst,
            ..
        } => canonical_link_key(desired_src, desired_dst),
        Diff::Unexpected {
            observed_src,
            observed_dst,
            ..
        }
        | Diff::Stale {
            observed_src,
            observed_dst,
            ..
        } => canonical_link_key(observed_src, observed_dst),
    }
}

/// A designed cable observed at undesigned endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RelocatedCable {
    src_device: String,
    src_port: String,
    dst_device: String,
    dst_port: String,
    cable_identity: String,
}

/// Result of a single tick — events that occurred.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TickResult {
    pub tick: u64,
    pub chaos_events: Vec<ChaosEvent>,
    /// Parallel-indexed to `chaos_events`. Each inner Vec holds durable
    /// physical targets affected by the event at the same index.
    #[serde(default)]
    pub chaos_event_targets: Vec<Vec<EventTarget>>,
    /// Parallel-indexed to `chaos_events`. For each failure event, the
    /// `ticket_id` it opened this tick (`Some`), or `None` if that failure
    /// did not open a new ticket (e.g. a duplicate or secondary damage).
    #[serde(default)]
    pub chaos_event_tickets: Vec<Option<u64>>,
    pub technician_events: Vec<TechnicianEvent>,
    /// Parallel-indexed to `technician_events`.
    #[serde(default)]
    pub technician_event_targets: Vec<Vec<EventTarget>>,
    pub new_tickets: Vec<u64>,
    pub snapshot: Option<ReconSnapshot>,
}

impl ChaosEngine {
    /// Create a new engine from a FabricDef (the desired state) and an
    /// explicit seed. There is no default seed: a caller that wants fresh
    /// entropy draws it and passes it here, where it is recorded.
    pub fn new(
        desired: FabricDef,
        chaos_config: ChaosConfig,
        technician_config: TechnicianConfig,
        seed: u64,
    ) -> anyhow::Result<Self> {
        let evidence = sim_evidence("chaos-sim-init", EvidenceKind::Synthetic, SIM_EPOCH);
        let mut observed = fabric_to_observed(&desired, evidence)?;
        observed.gathered_at = SIM_EPOCH;
        let initial_link_count = observed.links.len();

        // Pre-compute desired-as-observed for efficient link lookups
        let mut desired_as_observed = fabric_to_observed(
            &desired,
            sim_evidence("desired-reference", EvidenceKind::Desired, SIM_EPOCH),
        )?;
        desired_as_observed.gathered_at = SIM_EPOCH;
        let mut desired_link_index = HashMap::with_capacity(desired_as_observed.links.len());
        for (index, link) in desired_as_observed.links.iter().enumerate() {
            desired_link_index
                .entry(canonical_pair(&link.src_port, &link.dst_port))
                .or_insert(index);
        }
        let design_inventory = mutator::DesignInventory::from_fabric(&desired)?
            .with_design_links(&desired_as_observed.links);
        let domain = RunDomain::of(&desired);

        let rng = StdRng::seed_from_u64(seed);

        // Every desired link, so the plan covers exactly the run domain and
        // a cut internal link is ticketed like any other (RT-ARCH-772).
        let reconcile = IncrementalReconcile::new(
            &desired,
            &observed,
            &reconcile_options(),
            ReconcileLinkScope::All,
            SIM_EPOCH,
        );
        // Diffs present from the start are reported by the first tick.
        let pending = reconcile
            .plan(SIM_EPOCH)
            .diffs
            .iter()
            .map(diff_key)
            .collect();

        Ok(Self {
            desired,
            observed,
            tick: 0,
            chaos_config,
            tickets: TicketQueue::new(),
            technician: TechnicianModel::new(technician_config),
            timeline: SimTimeline::new(),
            stats_history: StatsHistory::new(),
            seed,
            rng,
            desired_as_observed,
            desired_link_index,
            design_inventory,
            domain,
            initial_link_count,
            relocated_cables: Vec::new(),
            reconcile,
            pending,
        })
    }

    /// Advance the simulation by one tick.
    pub fn tick(&mut self) -> TickResult {
        self.tick += 1;
        let current_tick = self.tick;
        let mut result = TickResult {
            tick: current_tick,
            ..Default::default()
        };

        // Phase 1: Chaos monkey
        self.phase_chaos(&mut result);

        // Phase 2: Reconciliation
        self.phase_reconciliation(&mut result);

        // Phase 3: Technician
        self.phase_technician(&mut result);

        result
    }

    /// Phase 1: Inject chaos events.
    fn phase_chaos(&mut self, result: &mut TickResult) {
        let prob = self.chaos_config.effective_probability();
        if !self.rng.gen_bool(prob.min(1.0).max(0.0)) {
            return;
        }

        let event_type = select_event_type(&self.chaos_config, &mut self.rng);
        let now = self.now();
        if let Some((event, originals)) = mutator::generate_event(
            &mut self.observed,
            event_type,
            &mut self.rng,
            &self.design_inventory,
            now,
        ) {
            // Build durable targets from the originals captured during mutation.
            // `link_index` on the event is only valid against pre-mutation
            // observed state — these targets carry cable/transceiver + endpoint identifiers.
            let targets: Vec<EventTarget> = originals
                .iter()
                .map(|link| self.durable_target(link, Some(&event)))
                .collect();
            for link in &originals {
                self.touch(link);
            }

            if let ChaosEvent::WrongCable {
                wrong_src_device,
                wrong_src_port,
                wrong_dst_device,
                wrong_dst_port,
                ..
            } = &event
            {
                self.pending
                    .insert(canonical_link_key(wrong_src_port, wrong_dst_port));
                if let Some(cable_identity) = targets.first().and_then(|t| t.cable_identity.clone())
                {
                    self.relocated_cables.retain(|r| {
                        !(r.src_device == *wrong_src_device
                            && r.src_port == *wrong_src_port
                            && r.dst_device == *wrong_dst_device
                            && r.dst_port == *wrong_dst_port)
                    });
                    self.relocated_cables.push(RelocatedCable {
                        src_device: wrong_src_device.clone(),
                        src_port: wrong_src_port.clone(),
                        dst_device: wrong_dst_device.clone(),
                        dst_port: wrong_dst_port.clone(),
                        cable_identity,
                    });
                }
            }

            let message = event.description();
            self.timeline
                .push(self.tick, TimelineEventKind::Chaos(event.clone()), message);
            result.chaos_events.push(event);
            result.chaos_event_targets.push(targets);
        }
    }

    /// Phase 2: Run reconciliation and create tickets from new diffs.
    fn phase_reconciliation(&mut self, result: &mut TickResult) {
        // Only the keys edited this tick, or whose staleness is due, are
        // re-evaluated; every other key's diffs are unchanged and either
        // ticketed already or covered by an open ticket.
        let touched = std::mem::take(&mut self.pending);
        let diffs = self.reconcile.refresh(&self.observed, &touched, self.now());

        // Size chaos_event_tickets to match chaos_events (populated in phase 1).
        result.chaos_event_tickets = vec![None; result.chaos_events.len()];

        // Create tickets for new diffs
        for diff in &diffs {
            // An open ticket already covers this incident: no new ticket,
            // so no repair data to build.
            if self.tickets.covers(diff) {
                continue;
            }
            let repair_data = self.build_repair_data(diff);

            if let Some(ticket_id) = self.tickets.create_from_diff(diff, self.tick, repair_data) {
                let desc = match diff {
                    Diff::Missing { description, .. } => description.clone(),
                    Diff::Unexpected { description, .. } => description.clone(),
                    Diff::Conflict { description, .. } => description.clone(),
                    Diff::Stale { description, .. } => description.clone(),
                };
                self.timeline.push(
                    self.tick,
                    TimelineEventKind::TicketCreated {
                        ticket_id,
                        description: desc.clone(),
                    },
                    format!("Ticket #{} created: {}", ticket_id, desc),
                );
                result.new_tickets.push(ticket_id);

                // Associate this new ticket with the chaos failure event that caused the diff.
                // Match by endpoint pair: diff endpoints vs chaos_event_targets[i] endpoints.
                let diff_endpoints = Self::canonical_endpoints_from_diff(diff);
                for (i, targets) in result.chaos_event_targets.iter().enumerate() {
                    if result.chaos_event_tickets[i].is_none()
                        && targets
                            .iter()
                            .any(|t| Self::target_canonical_endpoints(t) == diff_endpoints)
                    {
                        result.chaos_event_tickets[i] = Some(ticket_id);
                        break;
                    }
                }
            }
        }

        // Backfill: a repeat failure on a cable that already has an open ticket
        // does not open a NEW ticket (per-endpoint dedup in create_from_diff),
        // so the loop above leaves its event unticketed. Link it to the existing
        // open ticket so the repeat nests under that incident instead of
        // scattering into the ungrouped "Other events" bucket.
        for (i, targets) in result.chaos_event_targets.iter().enumerate() {
            if result.chaos_event_tickets[i].is_some() {
                continue;
            }
            for t in targets {
                let eps = Self::target_ticket_endpoints(t);
                if let Some(ticket_id) = self.tickets.open_ticket_id_for(&eps) {
                    result.chaos_event_tickets[i] = Some(ticket_id);
                    break;
                }
            }
        }

        // Record recon alert if there are diffs
        let summary = self.reconcile.summary().clone();
        if summary.missing + summary.unexpected + summary.conflicts + summary.stale > 0 {
            self.timeline.push(
                self.tick,
                TimelineEventKind::ReconAlert {
                    missing: summary.missing,
                    unexpected: summary.unexpected,
                    conflicts: summary.conflicts,
                },
                format!(
                    "Recon: {} missing, {} unexpected, {} conflicts",
                    summary.missing, summary.unexpected, summary.conflicts
                ),
            );
        }

        // Snapshot stats
        let snapshot = ReconSnapshot {
            window: TickWindow {
                start: self.tick,
                stop: self.tick + 1,
            },
            domain: self.domain.clone(),
            matched: summary.matched,
            missing: summary.missing,
            unexpected: summary.unexpected,
            conflicts: summary.conflicts,
            stale: summary.stale,
            total_desired: summary.total_desired,
            total_observed: summary.total_observed,
            open_tickets: self.tickets.open_count(),
            health_pct: ReconSnapshot::compute_health(summary.matched, summary.total_desired),
        };
        self.stats_history.push(snapshot.clone());
        result.snapshot = Some(snapshot);
    }

    /// Phase 3: Advance the technician state machine.
    fn phase_technician(&mut self, result: &mut TickResult) {
        // If technician is idle, try to pick a ticket
        let available_ticket = if matches!(
            self.technician.state,
            crate::technician::TechnicianState::Idle
        ) {
            self.tickets.pick_next().map(|t| t.clone())
        } else {
            None
        };

        let tech_event = self
            .technician
            .tick(available_ticket.as_ref(), &mut self.rng);

        if let Some(event) = tech_event {
            // Capture targets up-front so the parallel index in
            // `result.technician_event_targets` always lines up with the
            // event we're about to push.
            let targets = self.targets_for_ticket(event.ticket_id());
            match &event {
                TechnicianEvent::PickedUpTicket { ticket_id } => {
                    self.timeline.push(
                        self.tick,
                        TimelineEventKind::Technician(event.clone()),
                        format!("Technician picked up ticket #{}", ticket_id),
                    );
                }
                TechnicianEvent::ArrivedAtSite { ticket_id } => {
                    self.timeline.push(
                        self.tick,
                        TimelineEventKind::Technician(event.clone()),
                        format!("Technician arrived at site for ticket #{}", ticket_id),
                    );
                }
                TechnicianEvent::RepairCompleted { ticket_id } => {
                    let ticket_id = *ticket_id;
                    // Apply the repair
                    self.apply_repair(ticket_id);
                    self.resolve_ticket(ticket_id);
                    self.timeline.push(
                        self.tick,
                        TimelineEventKind::Technician(event.clone()),
                        format!("Repair completed for ticket #{}", ticket_id),
                    );
                }
                TechnicianEvent::RepairBotched { ticket_id } => {
                    let ticket_id = *ticket_id;
                    // Resolve the original ticket but inject a secondary failure
                    self.resolve_ticket(ticket_id);
                    // Botch: cut a random cable as secondary damage, recorded
                    // as a chaos event so the next reconcile tickets it.
                    if let Some(idx) = mutator::choose_operational_link_index(
                        &self.observed,
                        &self.design_inventory,
                        &mut self.rng,
                    ) {
                        if let Some(original) = mutator::remove_link(&mut self.observed, idx) {
                            self.touch(&original);
                            let damage = ChaosEvent::CableCut { link_index: idx };
                            let targets = vec![self.durable_target(&original, Some(&damage))];
                            let message = format!(
                                "Botched repair of ticket #{}: {}",
                                ticket_id,
                                damage.description()
                            );
                            self.timeline.push(
                                self.tick,
                                TimelineEventKind::Chaos(damage.clone()),
                                message,
                            );
                            result.chaos_events.push(damage);
                            result.chaos_event_targets.push(targets);
                            result.chaos_event_tickets.push(None);
                        }
                    }
                    self.timeline.push(
                        self.tick,
                        TimelineEventKind::Technician(event.clone()),
                        format!(
                            "Repair BOTCHED for ticket #{} — secondary failure introduced",
                            ticket_id
                        ),
                    );
                }
            }
            result.technician_events.push(event);
            result.technician_event_targets.push(targets);
        }
    }

    fn targets_for_ticket(&self, ticket_id: u64) -> Vec<EventTarget> {
        self.tickets
            .get(ticket_id)
            .and_then(|t| t.repair_data.as_ref())
            .map(|rd| {
                rd.original_links
                    .iter()
                    .map(|link| self.durable_target(link, None))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Durable target of a pre-mutation link, carrying the persisted identity
    /// of its desired connection.
    fn durable_target(&self, link: &ObservedLink, event: Option<&ChaosEvent>) -> EventTarget {
        let mut target = match event {
            Some(event) => EventTarget::from_observed_for_event(link, event),
            None => EventTarget::from_observed(link),
        };
        target.cable_identity = self.persisted_cable_identity(link);
        target
    }

    /// Persisted identity of the cable on this observed link: the unique
    /// desired connection whose exact PortDef endpoints are the link's
    /// endpoints (either orientation), or the designed cable a wrong-cable
    /// event relocated onto exactly these observed endpoints.
    fn persisted_cable_identity(&self, link: &ObservedLink) -> Option<String> {
        let mut matches = self.desired.connections.iter().filter(|connection| {
            (connection.src_path == link.src_port && connection.dst_path == link.dst_port)
                || (connection.src_path == link.dst_port && connection.dst_path == link.src_port)
        });
        if let Some(connection) = matches.next() {
            if matches.next().is_some() {
                return None;
            }
            return Some(connection.canonical_cable_identity());
        }
        self.relocated_cables
            .iter()
            .find(|r| {
                (r.src_device == link.src_device
                    && r.src_port == link.src_port
                    && r.dst_device == link.dst_device
                    && r.dst_port == link.dst_port)
                    || (r.src_device == link.dst_device
                        && r.src_port == link.dst_port
                        && r.dst_device == link.src_device
                        && r.dst_port == link.src_port)
            })
            .map(|r| r.cable_identity.clone())
    }

    /// Build repair data from a diff by finding the matching original link info.
    fn build_repair_data(&self, diff: &Diff) -> Option<RepairData> {
        match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => {
                // Find original link from the desired fabric's connections
                let original = self.find_desired_link(desired_src, desired_dst)?;
                Some(RepairData {
                    original_links: vec![original],
                    action: TicketAction::RestoreLink,
                })
            }
            Diff::Conflict {
                desired_src,
                desired_dst,
                ..
            } => {
                let original = self.find_desired_link(desired_src, desired_dst)?;
                Some(RepairData {
                    original_links: vec![original],
                    action: TicketAction::FixDegradation,
                })
            }
            Diff::Unexpected {
                observed_src,
                observed_dst,
                ..
            } => {
                let wrong = self.observed.links.iter().find(|link| {
                    (link.src_port == *observed_src && link.dst_port == *observed_dst)
                        || (link.src_port == *observed_dst && link.dst_port == *observed_src)
                })?;
                Some(RepairData {
                    original_links: vec![],
                    action: TicketAction::FixWrongCable {
                        wrong_src_device: wrong.src_device.clone(),
                        wrong_src_port: wrong.src_port.clone(),
                        wrong_dst_device: wrong.dst_device.clone(),
                        wrong_dst_port: wrong.dst_port.clone(),
                    },
                })
            }
            Diff::Stale { .. } => None,
        }
    }

    /// Find a desired link from its exact opaque PortDef endpoint identities.
    ///
    /// A repair restores the designed link: `restore_link` re-stamps its
    /// evidence, so only the designed attributes matter.
    fn find_desired_link(&self, src: &str, dst: &str) -> Option<ObservedLink> {
        self.desired_link_index
            .get(&canonical_pair(src, dst))
            .map(|&index| self.desired_as_observed.links[index].clone())
    }

    /// Record that the observed link at `link`'s endpoints changed.
    fn touch(&mut self, link: &ObservedLink) {
        self.pending
            .insert(canonical_link_key(&link.src_port, &link.dst_port));
    }

    /// Resolve a ticket. Its key is re-evaluated, so a diff the repair did
    /// not clear opens a new ticket, as a full reconciliation would.
    fn resolve_ticket(&mut self, ticket_id: u64) {
        if let Some(ticket) = self.tickets.get(ticket_id) {
            let (a, b) = ticket.endpoints.clone();
            self.pending.insert((a, b));
        }
        self.tickets.resolve(ticket_id, self.tick);
    }

    /// Apply a repair by restoring original links from the ticket's repair data.
    fn apply_repair(&mut self, ticket_id: u64) {
        let now = self.now();
        let repair_data = self
            .tickets
            .get(ticket_id)
            .and_then(|t| t.repair_data.clone());

        if let Some(data) = repair_data {
            match &data.action {
                TicketAction::RestoreLink | TicketAction::FixDegradation => {
                    for link in &data.original_links {
                        self.touch(link);
                        // Remove any existing version of this link first
                        self.observed.links.retain(|l| {
                            !(l.src_device == link.src_device
                                && l.dst_device == link.dst_device
                                && l.src_port == link.src_port
                                && l.dst_port == link.dst_port)
                        });
                        mutator::restore_link(&mut self.observed, link.clone(), now);
                    }
                }
                TicketAction::FixWrongCable {
                    wrong_src_device,
                    wrong_src_port,
                    wrong_dst_device,
                    wrong_dst_port,
                } => {
                    self.pending
                        .insert(canonical_link_key(wrong_src_port, wrong_dst_port));
                    mutator::remove_wrong_link(
                        &mut self.observed,
                        wrong_src_device,
                        wrong_src_port,
                        wrong_dst_device,
                        wrong_dst_port,
                    );
                    // Also restore original links if available
                    for link in &data.original_links {
                        self.touch(link);
                        mutator::restore_link(&mut self.observed, link.clone(), now);
                    }
                }
            }
        }
    }

    // --- Endpoint matching helpers ---

    /// Compute a canonical `(String, String)` endpoint pair from a diff.
    ///
    /// Every diff variant stores exact opaque port identities.
    fn canonical_endpoints_from_diff(diff: &Diff) -> (String, String) {
        let (a, b) = match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => (desired_src.clone(), desired_dst.clone()),
            Diff::Conflict {
                desired_src,
                desired_dst,
                ..
            } => (desired_src.clone(), desired_dst.clone()),
            Diff::Unexpected {
                observed_src,
                observed_dst,
                ..
            } => (observed_src.clone(), observed_dst.clone()),
            Diff::Stale {
                observed_src,
                observed_dst,
                ..
            } => (observed_src.clone(), observed_dst.clone()),
        };
        // Return in sorted (canonical) order.
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    }

    /// Compute a canonical `(String, String)` endpoint pair from an `EventTarget`.
    fn target_canonical_endpoints(target: &EventTarget) -> (String, String) {
        let a = target.src_port.clone();
        let b = target.dst_port.clone();
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    }

    /// Exact port-identity pair used by `TicketQueue` for incident deduplication.
    fn target_ticket_endpoints(target: &EventTarget) -> (String, String) {
        Self::target_canonical_endpoints(target)
    }

    // --- Accessors ---

    /// Simulated time of the current tick: `SIM_EPOCH + tick * SIM_TICK`.
    /// Every evidence timestamp and reconciliation reads this clock, never
    /// the wall clock, so a run is a function of design, config and seed.
    pub fn now(&self) -> DateTime<Utc> {
        let seconds = i64::try_from(self.tick).unwrap_or(i64::MAX);
        chrono::Duration::try_seconds(seconds.saturating_mul(SIM_TICK_SECONDS))
            .and_then(|elapsed| SIM_EPOCH.checked_add_signed(elapsed))
            .unwrap_or(DateTime::<Utc>::MAX_UTC)
    }

    pub fn current_tick(&self) -> u64 {
        self.tick
    }

    /// The explicit seed this engine was constructed with.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The reconciliation domain every snapshot of this engine covers.
    pub fn domain(&self) -> &RunDomain {
        &self.domain
    }

    pub fn health_pct(&self) -> f64 {
        self.stats_history.latest().map_or(100.0, |s| s.health_pct)
    }

    pub fn desired(&self) -> &FabricDef {
        &self.desired
    }

    pub fn observed(&self) -> &ObservedTopology {
        &self.observed
    }

    pub fn update_chaos_config(&mut self, config: ChaosConfig) {
        self.chaos_config = config;
    }

    pub fn update_technician_config(&mut self, config: TechnicianConfig) {
        self.technician.config = config;
    }
}

#[cfg(test)]
mod tickresult_tests {
    use super::*;

    #[test]
    fn tick_result_has_event_target_vectors() {
        let result = TickResult::default();
        assert!(result.chaos_event_targets.is_empty());
        assert!(result.technician_event_targets.is_empty());
    }

    /// Build a small deterministic fabric with two leaf switches connected to
    /// a spine switch.  Uses only `fabric_dsl` types.
    fn build_small_fabric() -> fabric_model::FabricDef {
        use fabric_model::{ConnectionDef, PortDef, PortDirection, SwitchDef};

        let mut fabric = fabric_model::FabricDef::new("test-clos");

        // leaf-0 with 4 ports
        let leaf0_ports: Vec<PortDef> = (0..4)
            .map(|i| PortDef {
                index: i,
                path: format!("leaf0/p{}", i),
                direction: PortDirection::Up,
            })
            .collect();
        fabric.add_switch(SwitchDef {
            name: "leaf0".into(),
            path: "leaf0".into(),
            tier: "leaf".into(),
            num_ports: 4,
            ports: leaf0_ports,
            ..Default::default()
        });

        // leaf-1 with 4 ports
        let leaf1_ports: Vec<PortDef> = (0..4)
            .map(|i| PortDef {
                index: i,
                path: format!("leaf1/p{}", i),
                direction: PortDirection::Up,
            })
            .collect();
        fabric.add_switch(SwitchDef {
            name: "leaf1".into(),
            path: "leaf1".into(),
            tier: "leaf".into(),
            num_ports: 4,
            ports: leaf1_ports,
            ..Default::default()
        });

        // spine-0 with 4 ports
        let spine0_ports: Vec<PortDef> = (0..4)
            .map(|i| PortDef {
                index: i,
                path: format!("spine0/p{}", i),
                direction: PortDirection::Down,
            })
            .collect();
        fabric.add_switch(SwitchDef {
            name: "spine0".into(),
            path: "spine0".into(),
            tier: "spine".into(),
            num_ports: 4,
            ports: spine0_ports,
            ..Default::default()
        });

        // Connections: leaf0 p0-p1 → spine0 p0-p1; leaf1 p0-p1 → spine0 p2-p3
        for (src, dst) in &[
            ("leaf0/p0", "spine0/p0"),
            ("leaf0/p1", "spine0/p1"),
            ("leaf1/p0", "spine0/p2"),
            ("leaf1/p1", "spine0/p3"),
        ] {
            fabric.add_connection(ConnectionDef {
                src_path: src.to_string(),
                dst_path: dst.to_string(),
                positions: 2,
                length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
                length_unknown: None,
                cable_name: None,
                bundle_name: None,
                medium: fabric_model::CableMedium::Fiber,
                mate_key: None,
                polarity: None,
                segment_cable_ids: Vec::new(),
            });
        }

        fabric
    }

    /// RT-ARCH-756: with no alternative connector or length in the design,
    /// a degradation scales the cable's own length by a documented factor, in
    /// whole centimetres and never to the same length, and reconciliation
    /// reports it as an exact length conflict. A link without medium or
    /// length is never degraded.
    #[test]
    fn degradation_without_alternatives_perturbs_the_cable_own_length() {
        use crate::events::DegradationType;
        use crate::mutator::{DEGRADED_LENGTH_PERCENT_MAX, DEGRADED_LENGTH_PERCENT_MIN};

        let fabric = build_small_fabric();
        let engine = ChaosEngine::new(
            fabric.clone(),
            ChaosConfig::default(),
            TechnicianConfig::default(),
            1,
        )
        .expect("engine");
        let mut unknown = engine.desired_as_observed.links[0].clone();
        unknown.src_port = "leaf0/p3".into();
        unknown.dst_port = "spine0/p3".into();
        unknown.medium = None;
        unknown.length_m = None;
        let unknown_index = engine.desired_as_observed.links.len();
        let mut rng = StdRng::seed_from_u64(11);
        for _ in 0..200 {
            let mut observed = engine.desired_as_observed.clone();
            observed.links.push(unknown.clone());
            let (event, originals) = mutator::generate_event(
                &mut observed,
                crate::events::EventType::Degradation,
                &mut rng,
                &engine.design_inventory,
                engine.now(),
            )
            .expect("a degradable link");
            let ChaosEvent::CableDegradation {
                link_index,
                degradation: DegradationType::LengthChanged { new_length_m },
            } = event
            else {
                panic!("only a length change is available: {event:?}");
            };
            assert_ne!(link_index, unknown_index, "no invented value");
            let own =
                fabric_model::numeric::positive_whole_centimeters(originals[0].length_m.unwrap())
                    .unwrap();
            let cm = fabric_model::numeric::positive_whole_centimeters(new_length_m)
                .unwrap_or_else(|| panic!("{new_length_m} m is not whole centimetres"));
            assert_eq!(own, 300);
            assert_ne!(cm, own);
            assert!(
                (own * DEGRADED_LENGTH_PERCENT_MIN).div_ceil(100) <= cm
                    && cm <= own * DEGRADED_LENGTH_PERCENT_MAX / 100,
                "{cm} cm outside the documented factor range of {own} cm"
            );

            observed.links.pop();
            let plan = fabric_reconcile::reconcile_at(
                &fabric,
                &observed,
                &ReconcileOptions {
                    lens: Lens::DesiredOnly,
                    stale_days: 90,
                },
                ReconcileLinkScope::All,
                engine.now(),
            );
            assert!(
                plan.diffs.iter().any(|diff| matches!(
                    diff,
                    Diff::Conflict { field, description, .. }
                        if field == "length_m" && description.contains("exact length mismatch")
                )),
                "{:?}",
                plan.diffs
            );
        }
    }

    #[test]
    fn chaos_event_tickets_aligns_failures_to_their_ticket() {
        use crate::config::{ChaosConfig, TechnicianConfig};

        let fabric = build_small_fabric();
        let mut engine = ChaosEngine::new(
            fabric,
            ChaosConfig {
                event_probability: 1.0,
                intensity: 1.0,
                weight_cable_cut: 100,
                weight_degradation: 0,
                weight_wrong_cable: 0,
                weight_bundle_damage: 0,
                weight_transceiver_flap: 0,
                ..Default::default()
            },
            TechnicianConfig::default(),
            42,
        )
        .expect("exact chaos seed projection");

        let mut found = false;
        for _ in 0..300 {
            let r = engine.tick();
            assert_eq!(
                r.chaos_event_tickets.len(),
                r.chaos_events.len(),
                "chaos_event_tickets must be index-aligned with chaos_events"
            );
            for i in 0..r.chaos_events.len() {
                if let Some(tid) = r.chaos_event_tickets[i] {
                    // A ticket id recorded for a failure must reference a real ticket.
                    assert!(
                        engine.tickets.get(tid).is_some(),
                        "ticket_id {} must reference a real ticket",
                        tid
                    );
                    found = true;
                }
            }
            if found {
                break;
            }
        }
        assert!(found, "expected at least one failure that opened a ticket");
    }

    #[test]
    fn chaos_event_tickets_backfills_repeat_failure_to_open_ticket() {
        use crate::config::{ChaosConfig, TechnicianConfig};

        let fabric = build_small_fabric();
        let mut engine = ChaosEngine::new(
            fabric,
            ChaosConfig {
                event_probability: 1.0,
                intensity: 1.0,
                // Degradation leaves the link present (unlike a cut, which makes
                // it vanish), so the same cable can be hit again while its ticket
                // is still open — exactly the repeat-failure case we backfill.
                weight_cable_cut: 0,
                weight_degradation: 100,
                weight_wrong_cable: 0,
                weight_bundle_damage: 0,
                weight_transceiver_flap: 0,
                ..Default::default()
            },
            // Repairs never complete in the test window, so tickets stay open
            // and a repeat failure on the same cable finds an existing ticket.
            TechnicianConfig {
                travel_ticks: 1_000_000,
                repair_ticks: 1_000_000,
                error_rate: 0.0,
            },
            7,
        )
        .expect("exact chaos seed projection");

        let mut backfilled = false;
        for _ in 0..500 {
            let r = engine.tick();
            for i in 0..r.chaos_events.len() {
                if let Some(tid) = r.chaos_event_tickets[i] {
                    // A backfilled link references a ticket opened on an earlier
                    // tick — i.e. not created this tick — but still a real ticket.
                    if !r.new_tickets.contains(&tid) {
                        assert!(
                            engine.tickets.get(tid).is_some(),
                            "backfilled ticket_id {} must reference a real ticket",
                            tid
                        );
                        backfilled = true;
                    }
                }
            }
            if backfilled {
                break;
            }
        }
        assert!(
            backfilled,
            "expected a repeat failure to inherit an existing open ticket's id"
        );
    }

    /// RT-ARCH-054: repair lookups must not depend on hash-map iteration
    /// order. When several captured originals share an endpoint pair, the
    /// earliest capture (the state before the first chaos event) is restored.
    /// build_small_fabric with spare spine ports (wrong cables) and a
    /// declared bundle (bundle damage).
    fn rich_fabric() -> fabric_model::FabricDef {
        let mut fabric = build_small_fabric();
        let spine = fabric
            .switches
            .iter_mut()
            .find(|sw| sw.path == "spine0")
            .expect("spine");
        for i in 4..8 {
            spine.ports.push(fabric_model::PortDef {
                index: i,
                path: format!("spine0/p{i}"),
                direction: fabric_model::PortDirection::Down,
            });
        }
        spine.num_ports = 8;
        for connection in fabric.connections.iter_mut().take(2) {
            connection.bundle_name = Some("trunk-0".into());
        }
        fabric
    }

    fn every_event() -> ChaosConfig {
        ChaosConfig {
            event_probability: 0.3,
            intensity: 1.0,
            weight_cable_cut: 20,
            weight_degradation: 20,
            weight_wrong_cable: 20,
            weight_bundle_damage: 20,
            weight_transceiver_flap: 20,
            ..Default::default()
        }
    }

    #[test]
    fn quiet_ticks_reconcile_no_links() {
        let mut engine = ChaosEngine::new(
            rich_fabric(),
            ChaosConfig {
                event_probability: 0.0,
                ..Default::default()
            },
            TechnicianConfig::default(),
            3,
        )
        .expect("engine");
        let constructed = engine.reconcile.evaluated_keys();
        for _ in 0..50 {
            engine.tick();
        }
        assert_eq!(engine.reconcile.evaluated_keys(), constructed);

        engine.chaos_config = ChaosConfig {
            event_probability: 1.0,
            intensity: 1.0,
            weight_cable_cut: 100,
            weight_degradation: 0,
            weight_wrong_cable: 0,
            weight_bundle_damage: 0,
            weight_transceiver_flap: 0,
            ..Default::default()
        };
        let result = engine.tick();
        assert!(matches!(
            result.chaos_events.as_slice(),
            [ChaosEvent::CableCut { .. }]
        ));
        assert_eq!(engine.reconcile.evaluated_keys(), constructed + 1);
    }

    #[test]
    fn incremental_and_full_reconciliation_produce_the_same_run() {
        let fabric = rich_fabric();
        let technician = TechnicianConfig {
            travel_ticks: 2,
            repair_ticks: 2,
            error_rate: 0.5,
        };
        let mut kinds = std::collections::HashSet::new();
        for seed in 1..=8 {
            let new = || {
                ChaosEngine::new(fabric.clone(), every_event(), technician.clone(), seed)
                    .expect("engine")
            };
            let (mut full, mut incremental) = (new(), new());
            for _ in 0..200 {
                // HEAD's behaviour through the same code: every key, every tick.
                let every: BTreeSet<LinkKey> = full
                    .desired_as_observed
                    .links
                    .iter()
                    .chain(&full.observed.links)
                    .map(|link| canonical_link_key(&link.src_port, &link.dst_port))
                    .collect();
                full.pending.extend(every);
                let a = full.tick();
                let b = incremental.tick();
                for event in &a.chaos_events {
                    kinds.insert(std::mem::discriminant(event));
                }
                assert_eq!(
                    serde_json::to_string(&a).unwrap(),
                    serde_json::to_string(&b).unwrap(),
                    "seed {seed} tick {}",
                    a.tick
                );
                assert_eq!(
                    serde_json::to_string(&(&full.tickets, &full.timeline)).unwrap(),
                    serde_json::to_string(&(&incremental.tickets, &incremental.timeline)).unwrap()
                );
                // The plan, brought up to date with the edits pending for
                // the next reconciliation (the technician phase runs after
                // this tick's), equals a full reconciliation now.
                let now = incremental.now();
                let mut probe = incremental.reconcile.clone();
                probe.refresh(&incremental.observed, &incremental.pending, now);
                assert_eq!(
                    probe.plan(now),
                    fabric_reconcile::reconcile_at(
                        &incremental.desired,
                        &incremental.observed,
                        &reconcile_options(),
                        ReconcileLinkScope::All,
                        now,
                    ),
                    "seed {seed} tick {}",
                    a.tick
                );
            }
        }
        assert!(kinds.len() >= 4, "{} event kinds exercised", kinds.len());
    }

    /// RT-ARCH-756 (replaces the RT-054 earliest-original guard): after
    /// three degradations and a cut of one link, repairs restore the designed
    /// length and connector.
    #[test]
    fn repairs_restore_the_designed_link_after_repeated_damage() {
        let mut engine = ChaosEngine::new(
            build_small_fabric(),
            ChaosConfig {
                event_probability: 0.0,
                ..Default::default()
            },
            TechnicianConfig::default(),
            1,
        )
        .expect("engine");
        let designed = engine.desired_as_observed.links[0].clone();
        let at = |engine: &ChaosEngine| {
            engine
                .observed
                .links
                .iter()
                .position(|link| {
                    canonical_pair(&link.src_port, &link.dst_port)
                        == canonical_pair(&designed.src_port, &designed.dst_port)
                })
                .expect("link observed")
        };
        for (step, length_m) in [(1u64, 1.5), (2, 2.5), (3, 4.0)] {
            let index = at(&engine);
            let now = engine.now();
            mutator::degrade_link(
                &mut engine.observed,
                index,
                &crate::events::DegradationType::LengthChanged {
                    new_length_m: length_m,
                },
                now,
            );
            mutator::degrade_link(
                &mut engine.observed,
                index,
                &crate::events::DegradationType::ConnectorChanged {
                    new_connector: format!("wrong-{step}"),
                },
                now,
            );
            engine.touch(&designed);
            let mut result = TickResult::default();
            engine.phase_reconciliation(&mut result);
            let ticket = *result.new_tickets.first().expect("a conflict ticket");
            engine.apply_repair(ticket);
            engine.resolve_ticket(ticket);
            let repaired = &engine.observed.links[at(&engine)];
            assert_eq!(repaired.length_m, designed.length_m, "after damage {step}");
            assert_eq!(repaired.connector_type, designed.connector_type);
        }
        let index = at(&engine);
        mutator::remove_link(&mut engine.observed, index);
        engine.touch(&designed);
        let mut result = TickResult::default();
        engine.phase_reconciliation(&mut result);
        let ticket = *result.new_tickets.first().expect("a missing-link ticket");
        engine.apply_repair(ticket);
        let repaired = &engine.observed.links[at(&engine)];
        assert_eq!(repaired.length_m, designed.length_m);
        assert_eq!(repaired.connector_type, designed.connector_type);
        assert_eq!(repaired.medium, designed.medium);
    }
}
