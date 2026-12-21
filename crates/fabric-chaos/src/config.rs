use serde::{Deserialize, Serialize};

/// Configuration for the chaos monkey event generator.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChaosConfig {
    /// Probability of an event per tick (0.0 – 1.0).
    pub event_probability: f64,
    /// Global intensity multiplier applied to event_probability.
    pub intensity: f64,
    /// Relative weight for cable-cut events.
    pub weight_cable_cut: u32,
    /// Relative weight for cable-degradation events.
    pub weight_degradation: u32,
    /// Relative weight for wrong-cable events.
    pub weight_wrong_cable: u32,
    /// Relative weight for bundle-damage events.
    pub weight_bundle_damage: u32,
    /// Relative weight for transceiver-flapping events.
    #[serde(default = "default_weight_transceiver_flap")]
    pub weight_transceiver_flap: u32,
}

fn default_weight_transceiver_flap() -> u32 {
    5
}

impl Default for ChaosConfig {
    fn default() -> Self {
        Self {
            event_probability: 0.05,
            intensity: 1.0,
            weight_cable_cut: 40,
            weight_degradation: 30,
            weight_wrong_cable: 20,
            weight_bundle_damage: 10,
            weight_transceiver_flap: default_weight_transceiver_flap(),
        }
    }
}

impl ChaosConfig {
    /// Effective probability after intensity multiplier (clamped to 1.0).
    pub fn effective_probability(&self) -> f64 {
        (self.event_probability * self.intensity).min(1.0)
    }

    pub fn total_weight(&self) -> u32 {
        self.weight_cable_cut
            + self.weight_degradation
            + self.weight_wrong_cable
            + self.weight_bundle_damage
            + self.weight_transceiver_flap
    }
}

/// Configuration for the simulated technician.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicianConfig {
    /// Ticks spent traveling to the failure site.
    pub travel_ticks: u64,
    /// Ticks spent performing the repair.
    pub repair_ticks: u64,
    /// Probability of a botched repair (0.0 – 1.0).
    pub error_rate: f64,
}

impl Default for TechnicianConfig {
    fn default() -> Self {
        Self {
            travel_ticks: 10,
            repair_ticks: 15,
            error_rate: 0.05,
        }
    }
}

/// Named scenario presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scenario {
    CalmDay,
    BadDay,
    Disaster,
}

impl Scenario {
    pub fn chaos_config(&self) -> ChaosConfig {
        match self {
            Scenario::CalmDay => ChaosConfig {
                event_probability: 0.02,
                intensity: 0.5,
                ..Default::default()
            },
            Scenario::BadDay => ChaosConfig::default(),
            Scenario::Disaster => ChaosConfig {
                event_probability: 0.15,
                intensity: 2.0,
                ..Default::default()
            },
        }
    }

    pub fn technician_config(&self) -> TechnicianConfig {
        match self {
            Scenario::CalmDay => TechnicianConfig::default(),
            Scenario::BadDay => TechnicianConfig {
                error_rate: 0.08,
                ..Default::default()
            },
            Scenario::Disaster => TechnicianConfig {
                travel_ticks: 15,
                repair_ticks: 20,
                error_rate: 0.15,
            },
        }
    }
}
