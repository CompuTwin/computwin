use serde::{Deserialize, Serialize};

use crate::config::TechnicianConfig;
use crate::ticket::WorkTicket;

/// Current state of the simulated technician.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TechnicianState {
    /// Idle, waiting for the next ticket.
    Idle,
    /// Traveling to the failure site.
    Traveling {
        ticket_id: u64,
        ticks_remaining: u64,
    },
    /// Performing the repair.
    Repairing {
        ticket_id: u64,
        ticks_remaining: u64,
    },
}

/// Events produced by the technician state machine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TechnicianEvent {
    /// Technician picked up a ticket and started traveling.
    PickedUpTicket { ticket_id: u64 },
    /// Technician arrived at the site and started repair.
    ArrivedAtSite { ticket_id: u64 },
    /// Repair completed successfully.
    RepairCompleted { ticket_id: u64 },
    /// Repair botched — secondary failure introduced.
    RepairBotched { ticket_id: u64 },
}

impl TechnicianEvent {
    pub fn description(&self) -> String {
        match self {
            TechnicianEvent::PickedUpTicket { ticket_id } => {
                format!("Technician picked up ticket #{}", ticket_id)
            }
            TechnicianEvent::ArrivedAtSite { ticket_id } => {
                format!("Technician arrived at site for ticket #{}", ticket_id)
            }
            TechnicianEvent::RepairCompleted { ticket_id } => {
                format!("Technician completed repair for ticket #{}", ticket_id)
            }
            TechnicianEvent::RepairBotched { ticket_id } => {
                format!(
                    "Technician botched repair for ticket #{} — secondary failure",
                    ticket_id
                )
            }
        }
    }

    pub fn ticket_id(&self) -> u64 {
        match self {
            TechnicianEvent::PickedUpTicket { ticket_id }
            | TechnicianEvent::ArrivedAtSite { ticket_id }
            | TechnicianEvent::RepairCompleted { ticket_id }
            | TechnicianEvent::RepairBotched { ticket_id } => *ticket_id,
        }
    }
}

/// Simulated datacenter technician that picks up and resolves tickets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicianModel {
    pub state: TechnicianState,
    pub config: TechnicianConfig,
    pub repairs_completed: u64,
    pub repairs_botched: u64,
}

impl TechnicianModel {
    pub fn new(config: TechnicianConfig) -> Self {
        Self {
            state: TechnicianState::Idle,
            config,
            repairs_completed: 0,
            repairs_botched: 0,
        }
    }

    /// Advance the technician by one tick.
    /// Returns an event if a state transition occurred.
    ///
    /// When `Idle`, pass a ticket to pick up. The caller is responsible
    /// for calling `TicketQueue::pick_next()` and passing the result.
    pub fn tick(
        &mut self,
        available_ticket: Option<&WorkTicket>,
        rng: &mut impl rand::Rng,
    ) -> Option<TechnicianEvent> {
        match &self.state {
            TechnicianState::Idle => {
                if let Some(ticket) = available_ticket {
                    let ticket_id = ticket.id;
                    self.state = TechnicianState::Traveling {
                        ticket_id,
                        ticks_remaining: self.config.travel_ticks,
                    };
                    Some(TechnicianEvent::PickedUpTicket { ticket_id })
                } else {
                    None
                }
            }
            TechnicianState::Traveling {
                ticket_id,
                ticks_remaining,
            } => {
                let ticket_id = *ticket_id;
                let remaining = *ticks_remaining;
                if remaining <= 1 {
                    self.state = TechnicianState::Repairing {
                        ticket_id,
                        ticks_remaining: self.config.repair_ticks,
                    };
                    Some(TechnicianEvent::ArrivedAtSite { ticket_id })
                } else {
                    self.state = TechnicianState::Traveling {
                        ticket_id,
                        ticks_remaining: remaining - 1,
                    };
                    None
                }
            }
            TechnicianState::Repairing {
                ticket_id,
                ticks_remaining,
            } => {
                let ticket_id = *ticket_id;
                let remaining = *ticks_remaining;
                if remaining <= 1 {
                    self.state = TechnicianState::Idle;
                    // Roll for botch
                    if rng.gen_bool(self.config.error_rate.clamp(0.0, 1.0)) {
                        self.repairs_botched += 1;
                        Some(TechnicianEvent::RepairBotched { ticket_id })
                    } else {
                        self.repairs_completed += 1;
                        Some(TechnicianEvent::RepairCompleted { ticket_id })
                    }
                } else {
                    self.state = TechnicianState::Repairing {
                        ticket_id,
                        ticks_remaining: remaining - 1,
                    };
                    None
                }
            }
        }
    }

    /// Current ticket the technician is working on, if any.
    pub fn current_ticket_id(&self) -> Option<u64> {
        match &self.state {
            TechnicianState::Idle => None,
            TechnicianState::Traveling { ticket_id, .. } => Some(*ticket_id),
            TechnicianState::Repairing { ticket_id, .. } => Some(*ticket_id),
        }
    }

    /// Progress as fraction [0.0, 1.0] for the current task.
    pub fn progress(&self) -> f64 {
        match &self.state {
            TechnicianState::Idle => 0.0,
            TechnicianState::Traveling {
                ticks_remaining, ..
            } => {
                let total = self.config.travel_ticks as f64;
                if total == 0.0 {
                    return 1.0;
                }
                1.0 - (*ticks_remaining as f64 / total)
            }
            TechnicianState::Repairing {
                ticks_remaining, ..
            } => {
                let total = self.config.repair_ticks as f64;
                if total == 0.0 {
                    return 1.0;
                }
                1.0 - (*ticks_remaining as f64 / total)
            }
        }
    }

    pub fn state_label(&self) -> &'static str {
        match &self.state {
            TechnicianState::Idle => "idle",
            TechnicianState::Traveling { .. } => "traveling",
            TechnicianState::Repairing { .. } => "repairing",
        }
    }
}
