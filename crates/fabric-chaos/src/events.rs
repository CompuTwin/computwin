use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::config::ChaosConfig;

/// Operational label for transceiver flap events.
pub const TRANSCEIVER_FLAPPING_KIND: &str = "transceiver-flapping";

/// A chaos event injected into the simulated topology.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChaosEvent {
    /// A cable is completely severed — the link disappears from observed state.
    CableCut { link_index: usize },
    /// A cable degrades — attributes (length, connector_type) change.
    CableDegradation {
        link_index: usize,
        degradation: DegradationType,
    },
    /// A cable is plugged into the wrong port — original removed, new incorrect link added.
    WrongCable {
        removed_link_index: usize,
        wrong_src_device: String,
        wrong_src_port: String,
        wrong_dst_device: String,
        wrong_dst_port: String,
    },
    /// Physical damage to a bundle — multiple links affected.
    BundleDamage {
        /// Bundle identity: the persisted `ConnectionDef::bundle_name` whose member
        /// links were damaged.
        bundle_prefix: String,
        severity: BundleDamageSeverity,
        affected_link_indices: Vec<usize>,
    },
    /// A transceiver endpoint flaps — the attached link is temporarily absent.
    TransceiverFlap {
        link_index: usize,
        transceiver_id: String,
        device: String,
        port: String,
        peer_device: String,
        peer_port: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transceiver_form_factor: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connector_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_part_number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transceiver_part_number: Option<String>,
    },
}

impl ChaosEvent {
    pub fn description(&self) -> String {
        match self {
            ChaosEvent::CableCut { link_index } => {
                format!("Cable cut on link #{}", link_index)
            }
            ChaosEvent::CableDegradation {
                link_index,
                degradation,
            } => {
                format!(
                    "Cable degradation on link #{}: {:?}",
                    link_index, degradation
                )
            }
            ChaosEvent::WrongCable {
                removed_link_index, ..
            } => {
                format!(
                    "Wrong cable — link #{} moved to incorrect endpoints",
                    removed_link_index
                )
            }
            ChaosEvent::BundleDamage {
                bundle_prefix,
                severity,
                affected_link_indices,
            } => {
                format!(
                    "Bundle damage ({:?}) on '{}' — {} links affected",
                    severity,
                    bundle_prefix,
                    affected_link_indices.len()
                )
            }
            ChaosEvent::TransceiverFlap {
                transceiver_id,
                device,
                port,
                peer_device,
                peer_port,
                device_type,
                transceiver_form_factor,
                connector_type,
                device_part_number,
                transceiver_part_number,
                ..
            } => {
                let mut details = Vec::new();
                if let Some(form_factor) = transceiver_form_factor {
                    details.push(form_factor.as_str());
                }
                if let Some(connector_type) = connector_type {
                    details.push(connector_type.as_str());
                }
                if let Some(device_type) = device_type {
                    details.push(device_type.as_str());
                }
                if let Some(part_number) = transceiver_part_number
                    .as_ref()
                    .or(device_part_number.as_ref())
                {
                    details.push(part_number.as_str());
                }

                let detail_suffix = if details.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", details.join(", "))
                };
                format!(
                    "{} on {}{} ({}:{} to {}:{})",
                    TRANSCEIVER_FLAPPING_KIND,
                    transceiver_id,
                    detail_suffix,
                    device,
                    port,
                    peer_device,
                    peer_port
                )
            }
        }
    }
}

/// How a cable is degraded (attributes changed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DegradationType {
    /// Length changed (e.g., replaced with wrong-length cable).
    LengthChanged { new_length_m: f64 },
    /// Connector type changed (e.g., wrong breakout adapter).
    ConnectorChanged { new_connector: String },
}

/// Severity of bundle damage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BundleDamageSeverity {
    /// Some cables in the bundle are cut.
    Partial,
    /// All cables in the bundle are destroyed.
    Total,
}

/// Select a chaos event type based on weighted random draw.
pub fn select_event_type(config: &ChaosConfig, rng: &mut impl Rng) -> EventType {
    let total = config.total_weight();
    if total == 0 {
        return EventType::CableCut;
    }
    let roll = rng.gen_range(0..total);
    let mut acc = 0;

    acc += config.weight_cable_cut;
    if roll < acc {
        return EventType::CableCut;
    }

    acc += config.weight_degradation;
    if roll < acc {
        return EventType::Degradation;
    }

    acc += config.weight_wrong_cable;
    if roll < acc {
        return EventType::WrongCable;
    }

    acc += config.weight_bundle_damage;
    if roll < acc {
        return EventType::BundleDamage;
    }

    EventType::TransceiverFlap
}

/// Intermediate event type for weighted selection (before target is chosen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventType {
    CableCut,
    Degradation,
    WrongCable,
    BundleDamage,
    TransceiverFlap,
}

/// Durable identifiers for the physical target(s) affected by an event.
///
/// Each event in `TickResult.chaos_events` and `TickResult.technician_events`
/// has a parallel slice of these targets so consumers can reference a cable or
/// derived transceiver endpoint without indexing into transient observed-link
/// state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventTarget {
    pub cable_id: Option<String>,
    /// Persisted identity of the desired connection this target belongs to
    /// (`ConnectionDef::canonical_cable_identity` of the checked GraphIR),
    /// resolved by the engine from the exact PortDef endpoint identities.
    /// `None` for links that are not desired connections (e.g. a wrong cable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cable_identity: Option<String>,
    #[serde(default)]
    pub transceiver_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_device_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transceiver_form_factor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_part_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transceiver_part_number: Option<String>,
    pub src_device: String,
    pub src_port: String,
    pub dst_device: String,
    pub dst_port: String,
}

impl EventTarget {
    pub fn from_observed(link: &fabric_reconcile::ObservedLink) -> Self {
        Self {
            cable_id: link.cable_id.clone(),
            cable_identity: None,
            transceiver_id: None,
            target_device_type: None,
            transceiver_form_factor: None,
            connector_type: link.connector_type.clone(),
            device_part_number: None,
            transceiver_part_number: None,
            src_device: link.src_device.clone(),
            src_port: link.src_port.clone(),
            dst_device: link.dst_device.clone(),
            dst_port: link.dst_port.clone(),
        }
    }

    pub fn from_observed_for_event(
        link: &fabric_reconcile::ObservedLink,
        event: &ChaosEvent,
    ) -> Self {
        let mut target = Self::from_observed(link);
        if let ChaosEvent::TransceiverFlap {
            transceiver_id,
            device_type,
            transceiver_form_factor,
            connector_type,
            device_part_number,
            transceiver_part_number,
            ..
        } = event
        {
            target.transceiver_id = Some(transceiver_id.clone());
            target.target_device_type = device_type.clone();
            target.transceiver_form_factor = transceiver_form_factor.clone();
            if connector_type.is_some() {
                target.connector_type = connector_type.clone();
            }
            target.device_part_number = device_part_number.clone();
            target.transceiver_part_number = transceiver_part_number.clone();
        }
        target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_target_has_cable_id_and_endpoints() {
        let t = EventTarget {
            cable_id: Some("CAB-001".to_string()),
            cable_identity: None,
            transceiver_id: None,
            target_device_type: None,
            transceiver_form_factor: None,
            connector_type: Some("Mpo8".to_string()),
            device_part_number: None,
            transceiver_part_number: None,
            src_device: "leaf0".to_string(),
            src_port: "p1".to_string(),
            dst_device: "spine0".to_string(),
            dst_port: "p1".to_string(),
        };
        assert_eq!(t.cable_id.as_deref(), Some("CAB-001"));
        assert_eq!(t.src_device, "leaf0");
    }

    #[test]
    fn transceiver_flap_description_uses_operational_wording() {
        let event = ChaosEvent::TransceiverFlap {
            link_index: 0,
            transceiver_id: "transceiver:leaf0:p1".to_string(),
            device: "leaf0".to_string(),
            port: "p1".to_string(),
            peer_device: "spine0".to_string(),
            peer_port: "p1".to_string(),
            device_type: Some("switch".to_string()),
            transceiver_form_factor: Some("OSFP".to_string()),
            connector_type: Some("Mpo8".to_string()),
            device_part_number: Some("SW-800G-64-TH5-ACF".to_string()),
            transceiver_part_number: None,
        };

        assert!(event.description().contains(TRANSCEIVER_FLAPPING_KIND));
        assert!(event.description().contains("OSFP"));
    }
}
