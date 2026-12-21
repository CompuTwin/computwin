use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use fabric_reconcile::{Diff, ObservedLink};
use serde::{Deserialize, Serialize};

/// Priority level for a work ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TicketPriority {
    Low = 0,
    Medium = 1,
    High = 2,
    Critical = 3,
}

/// Current status of a work ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TicketStatus {
    Open,
    InProgress,
    Resolved,
}

/// What the technician needs to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TicketAction {
    /// Restore a removed link.
    RestoreLink,
    /// Fix degraded attributes on a link.
    FixDegradation,
    /// Remove wrong cable and restore correct one.
    FixWrongCable {
        wrong_src_device: String,
        wrong_src_port: String,
        wrong_dst_device: String,
        wrong_dst_port: String,
    },
}

/// Data needed to perform a repair.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairData {
    /// The original link(s) to restore.
    pub original_links: Vec<ObservedLink>,
    /// What action the technician should take.
    pub action: TicketAction,
}

/// A work ticket created from a reconciliation diff.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkTicket {
    pub id: u64,
    pub created_at_tick: u64,
    pub priority: TicketPriority,
    pub status: TicketStatus,
    pub description: String,
    /// Endpoints that this ticket covers (for dedup).
    pub endpoints: (String, String),
    /// Data needed for the technician to perform the repair.
    pub repair_data: Option<RepairData>,
    /// Tick when repair was completed (if resolved).
    pub resolved_at_tick: Option<u64>,
}

/// Manages the queue of work tickets.
///
/// Ticket ids are dense from 1, so lookup is direct. Open (and in-progress)
/// tickets are indexed by endpoints, and open tickets awaiting pickup by
/// `(priority, Reverse(created_at_tick), id)`; the indexes are derived state
/// and not serialized. Nothing reads a queue back, so it is not
/// `Deserialize`.
#[derive(Debug, Clone, Serialize)]
pub struct TicketQueue {
    tickets: Vec<WorkTicket>,
    next_id: u64,
    /// Open or in-progress ticket per canonical endpoint pair.
    #[serde(skip)]
    open_by_endpoints: BTreeMap<(String, String), u64>,
    /// Open tickets awaiting pickup; the last entry is picked next.
    #[serde(skip)]
    pickable: BTreeSet<(TicketPriority, Reverse<u64>, u64)>,
}

impl TicketQueue {
    pub fn new() -> Self {
        Self {
            tickets: Vec::new(),
            next_id: 1,
            open_by_endpoints: BTreeMap::new(),
            pickable: BTreeSet::new(),
        }
    }

    /// Look up a ticket by id (open or resolved).
    pub fn get(&self, id: u64) -> Option<&WorkTicket> {
        let index = usize::try_from(id.checked_sub(1)?).ok()?;
        self.tickets.get(index).filter(|ticket| ticket.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut WorkTicket> {
        let index = usize::try_from(id.checked_sub(1)?).ok()?;
        self.tickets.get_mut(index).filter(|ticket| ticket.id == id)
    }

    /// Canonical endpoints, description and priority of the incident `diff`
    /// reports.
    fn incident(diff: &Diff) -> ((String, String), &str, TicketPriority) {
        match diff {
            Diff::Missing {
                related: _,
                description,
                desired_src,
                desired_dst,
                run: _,
            } => (
                Self::canonical_endpoints(desired_src, desired_dst),
                description,
                TicketPriority::High,
            ),
            Diff::Unexpected {
                description,
                observed_src,
                observed_dst,
                ..
            } => (
                Self::canonical_endpoints(observed_src, observed_dst),
                description,
                TicketPriority::Medium,
            ),
            Diff::Conflict {
                description,
                desired_src,
                desired_dst,
                ..
            } => (
                Self::canonical_endpoints(desired_src, desired_dst),
                description,
                TicketPriority::Medium,
            ),
            Diff::Stale {
                description,
                observed_src,
                observed_dst,
                ..
            } => (
                Self::canonical_endpoints(observed_src, observed_dst),
                description,
                TicketPriority::Low,
            ),
        }
    }

    /// Whether an open ticket already covers the incident `diff` reports.
    pub fn covers(&self, diff: &Diff) -> bool {
        let (endpoints, _, _) = Self::incident(diff);
        self.open_by_endpoints.contains_key(&endpoints)
    }

    /// Create a ticket from a reconciliation diff if no open ticket already covers these endpoints.
    pub fn create_from_diff(
        &mut self,
        diff: &Diff,
        tick: u64,
        repair_data: Option<RepairData>,
    ) -> Option<u64> {
        let (endpoints, description, priority) = Self::incident(diff);

        // Dedup: skip if an open ticket already covers these endpoints
        if self.open_by_endpoints.contains_key(&endpoints) {
            return None;
        }

        let id = self.next_id;
        self.next_id += 1;

        self.open_by_endpoints.insert(endpoints.clone(), id);
        self.pickable.insert((priority, Reverse(tick), id));
        self.tickets.push(WorkTicket {
            id,
            created_at_tick: tick,
            priority,
            status: TicketStatus::Open,
            description: description.to_string(),
            endpoints,
            repair_data,
            resolved_at_tick: None,
        });

        Some(id)
    }

    /// Pick the next ticket to work on: highest priority, then oldest, then
    /// the newest id among equals.
    pub fn pick_next(&mut self) -> Option<&WorkTicket> {
        let (_, _, id) = self.pickable.pop_last()?;
        let ticket = self.get_mut(id)?;
        ticket.status = TicketStatus::InProgress;
        Some(ticket)
    }

    /// Mark a ticket as resolved.
    pub fn resolve(&mut self, ticket_id: u64, tick: u64) {
        let Some(ticket) = self.get_mut(ticket_id) else {
            return;
        };
        let was_open = ticket.status == TicketStatus::Open;
        let key = (ticket.priority, Reverse(ticket.created_at_tick), ticket.id);
        let endpoints = ticket.endpoints.clone();
        ticket.status = TicketStatus::Resolved;
        ticket.resolved_at_tick = Some(tick);
        if was_open {
            self.pickable.remove(&key);
        }
        if self.open_by_endpoints.get(&endpoints) == Some(&ticket_id) {
            self.open_by_endpoints.remove(&endpoints);
        }
    }

    pub fn open_count(&self) -> usize {
        self.open_by_endpoints.len()
    }

    pub fn resolved_count(&self) -> usize {
        self.tickets.len() - self.open_by_endpoints.len()
    }

    pub fn all_tickets(&self) -> &[WorkTicket] {
        &self.tickets
    }

    /// Open and in-progress tickets in id order.
    pub fn open_tickets(&self) -> Vec<&WorkTicket> {
        let mut ids: Vec<u64> = self.open_by_endpoints.values().copied().collect();
        ids.sort_unstable();
        ids.into_iter().filter_map(|id| self.get(id)).collect()
    }

    /// Id of an open (or in-progress) ticket covering `endpoints`, if any.
    pub fn open_ticket_id_for(&self, endpoints: &(String, String)) -> Option<u64> {
        self.open_by_endpoints.get(endpoints).copied()
    }

    fn canonical_endpoints(a: &str, b: &str) -> (String, String) {
        if a <= b {
            (a.to_string(), b.to_string())
        } else {
            (b.to_string(), a.to_string())
        }
    }
}

impl Default for TicketQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use rand::{Rng, SeedableRng};

    use super::*;

    /// The pre-index linear queue: a scan per operation.
    #[derive(Default)]
    struct Reference {
        tickets: Vec<(u64, TicketPriority, u64, TicketStatus, (String, String))>,
    }

    impl Reference {
        fn open_for(&self, endpoints: &(String, String)) -> Option<u64> {
            self.tickets
                .iter()
                .find(|t| t.3 != TicketStatus::Resolved && t.4 == *endpoints)
                .map(|t| t.0)
        }

        fn pick(&mut self) -> Option<u64> {
            let index = self
                .tickets
                .iter()
                .enumerate()
                .filter(|(_, t)| t.3 == TicketStatus::Open)
                .max_by(|(_, a), (_, b)| a.1.cmp(&b.1).then(b.2.cmp(&a.2)))
                .map(|(i, _)| i)?;
            self.tickets[index].3 = TicketStatus::InProgress;
            Some(self.tickets[index].0)
        }
    }

    #[test]
    fn indexed_queue_matches_a_linear_reference() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(756);
        let mut queue = TicketQueue::new();
        let mut reference = Reference::default();
        let ports: Vec<String> = (0..12).map(|p| format!("port-{p}")).collect();
        let mut tick = 0u64;
        for _ in 0..10_000 {
            if rng.gen_bool(0.3) {
                tick += 1;
            }
            match rng.gen_range(0..3) {
                0 => {
                    let a = ports[rng.gen_range(0..ports.len())].clone();
                    let b = ports[rng.gen_range(0..ports.len())].clone();
                    let diff = match rng.gen_range(0..4) {
                        0 => Diff::Missing {
                            related: Vec::new(),
                            description: String::new(),
                            desired_src: a,
                            desired_dst: b,
                            run: None,
                        },
                        1 => Diff::Conflict {
                            description: String::new(),
                            desired_src: a,
                            desired_dst: b,
                            field: String::new(),
                            desired_value: String::new(),
                            observed_value: String::new(),
                            evidence: fabric_reconcile::Evidence::synthetic_now("t"),
                            run: None,
                        },
                        2 => Diff::Unexpected {
                            related: Vec::new(),
                            description: String::new(),
                            observed_src: a,
                            observed_dst: b,
                            cable_id: None,
                            evidence: fabric_reconcile::Evidence::synthetic_now("t"),
                            run: None,
                        },
                        _ => Diff::Stale {
                            description: String::new(),
                            observed_src: a,
                            observed_dst: b,
                            days_since_seen: 1,
                            evidence: fabric_reconcile::Evidence::synthetic_now("t"),
                        },
                    };
                    let (endpoints, _, priority) = TicketQueue::incident(&diff);
                    let expected = if reference.open_for(&endpoints).is_some() {
                        None
                    } else {
                        let id = reference.tickets.len() as u64 + 1;
                        reference
                            .tickets
                            .push((id, priority, tick, TicketStatus::Open, endpoints));
                        Some(id)
                    };
                    assert_eq!(queue.covers(&diff), expected.is_none());
                    assert_eq!(queue.create_from_diff(&diff, tick, None), expected);
                }
                1 => {
                    assert_eq!(queue.pick_next().map(|t| t.id), reference.pick());
                }
                _ => {
                    if reference.tickets.is_empty() {
                        continue;
                    }
                    let id = rng.gen_range(1..=reference.tickets.len() as u64);
                    reference.tickets[id as usize - 1].3 = TicketStatus::Resolved;
                    queue.resolve(id, tick);
                }
            }
            let open = reference
                .tickets
                .iter()
                .filter(|t| t.3 != TicketStatus::Resolved)
                .count();
            assert_eq!(queue.open_count(), open);
            assert_eq!(queue.resolved_count(), reference.tickets.len() - open);
            for port_a in &ports[..3] {
                for port_b in &ports[..3] {
                    let endpoints = TicketQueue::canonical_endpoints(port_a, port_b);
                    assert_eq!(
                        queue.open_ticket_id_for(&endpoints),
                        reference.open_for(&endpoints)
                    );
                }
            }
        }
        assert!(queue.resolved_count() > 100, "{}", queue.resolved_count());
    }
}
