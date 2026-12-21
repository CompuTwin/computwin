//! Transceiver and connector catalog types with lane-level breakout validation.
//!
//! This module provides a physical-layer model of transceivers and their breakout
//! into individual connectors. A `TransceiverDef` maps its physical connector
//! faces through a `ConnectorSpec` catalog; electrical lane count and rate are
//! derived from that physical mapping rather than authored twice.

use anyhow::{bail, Result};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

use crate::components::PlaneEndpointUnit;
pub use crate::connector_geometry::{
    default_connector_catalog, ActiveTxRxPair, CheckedConnectorCatalog,
    ConnectorCatalogAdmissionError, ConnectorCatalogSelection, ConnectorProfileDefect,
    ConnectorSpec, ExactBpsRate, CONNECTOR_CATALOG_CAPABILITY_SCHEMA,
};
use crate::tier_error::{Result as TierResult, TierError};

/// Transceiver definition with lane-level breakout specification.
///
/// The `breakout` list is the source of truth for physical connectors and
/// electrical pairs. Redundant authored `lanes` and `lane_speed_gbps` fields
/// are rejected so they cannot be mistaken for overrides.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransceiverDef {
    /// Physical form factor (e.g., "OSFP-XD", "QSFP-DD").
    pub form_factor: String,
    /// Aggregate capacity in Gbps (e.g., 800).
    pub capacity_gbps: u32,
    /// Nonempty ordered list of one or more physical connector faces.
    ///
    /// The combined canonical profiles must expose at least one active Tx/Rx
    /// pair; lane count and rate derive from the complete list.
    pub breakout: Vec<BreakoutGroup>,
}

pub fn deserialize_positive_capacity_gbps<'de, D>(
    deserializer: D,
) -> std::result::Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    let capacity = u32::deserialize(deserializer)?;
    if capacity == 0 {
        return Err(serde::de::Error::custom(
            "transceiver capacity_gbps must be positive",
        ));
    }
    Ok(capacity)
}

/// Deserialize an installed transceiver's exact aggregate capacity in bit/s
/// (RT-ARCH-766), rejecting zero.
pub fn deserialize_positive_capacity_bps<'de, D>(
    deserializer: D,
) -> std::result::Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    let capacity = u64::deserialize(deserializer)?;
    if capacity == 0 {
        return Err(serde::de::Error::custom(
            "transceiver capacity_bps must be positive",
        ));
    }
    Ok(capacity)
}

/// A group of lanes mapped to a physical connector.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakoutGroup {
    /// Connector type name, must exist in the connector catalog.
    pub connector: String,
}

/// Derive the total electrical tx/rx pair count for ordered connector faces.
///
/// Every connector type must be present in `catalog`. An empty face list is
/// rejected because it cannot establish a lane count.
pub fn lane_count_for_connector_types(
    connector_types: &[String],
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<u32> {
    let mut total_lanes = 0u32;
    for connector_type in connector_types {
        let spec = catalog
            .get(connector_type)
            .ok_or_else(|| anyhow::anyhow!("unknown connector type: {connector_type}"))?;
        total_lanes = total_lanes
            .checked_add(spec.active_pair_count()?)
            .ok_or_else(|| anyhow::anyhow!("lane count overflow"))?;
    }
    if total_lanes == 0 {
        bail!("transceiver must provide at least one active tx/rx pair");
    }
    Ok(total_lanes)
}

/// Whole-gigabit capacity of a legacy record, in bit/s.
pub fn gbps_to_bps(capacity_gbps: u32) -> u64 {
    u64::from(capacity_gbps) * 1_000_000_000
}

/// Exact decimal Gbit/s spelling of a bit/s capacity, for display only
/// (RT-ARCH-766): `400`, `2.5`, `0.1`. No rounding; trailing zeros dropped.
pub fn exact_gbps_display(capacity_bps: u64) -> String {
    let (whole, fraction) = (capacity_bps / 1_000_000_000, capacity_bps % 1_000_000_000);
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:09}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// Validate aggregate capacity against explicit connector-pair geometry.
pub fn validate_capacity_for_connector_types(
    capacity_bps: u64,
    connector_types: &[String],
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<()> {
    lane_rate_for_connector_types(capacity_bps, connector_types, catalog)?;
    Ok(())
}

/// Derive exact per-pair lane rate in bit/s as aggregate capacity divided by
/// active pairs, so sub-gigabit and fractional-gigabit optics stay exact.
pub fn lane_rate_for_connector_types(
    capacity_bps: u64,
    connector_types: &[String],
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<ExactBpsRate> {
    if capacity_bps == 0 {
        bail!("transceiver capacity must be positive");
    }
    ExactBpsRate::from_capacity_and_active_pair_count(
        capacity_bps,
        u64::from(lane_count_for_connector_types(connector_types, catalog)?),
    )
}

impl TransceiverDef {
    /// Derive electrical tx/rx lane-pair count from the ordered connector faces.
    pub fn lane_count(&self, catalog: &BTreeMap<String, ConnectorSpec>) -> Result<u32> {
        lane_count_for_connector_types(&self.connector_types(), catalog)
    }

    /// Validate connector shape and aggregate capacity.
    pub fn validate(&self, catalog: &BTreeMap<String, ConnectorSpec>) -> Result<()> {
        validate_capacity_for_connector_types(
            gbps_to_bps(self.capacity_gbps),
            &self.connector_types(),
            catalog,
        )
    }

    /// Ordered physical connector-face profile identities.
    pub fn connector_types(&self) -> Vec<String> {
        self.breakout
            .iter()
            .map(|group| group.connector.clone())
            .collect()
    }
}

/// Number of logical fabric endpoints exposed by one physical transceiver.
///
/// Connector mode exposes one endpoint per breakout face. Lane mode exposes
/// the exact electrical tx/rx pair count derived from the caller's connector
/// catalog; there is no default-opening variant (RT-ARCH-104 outcome 8).
pub fn transceiver_endpoint_multiplier(
    transceiver: &TransceiverDef,
    unit: PlaneEndpointUnit,
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> TierResult<u32> {
    match unit {
        PlaneEndpointUnit::Connector => u32::try_from(transceiver.breakout.len())
            .ok()
            .filter(|count| *count > 0)
            .ok_or_else(|| {
                TierError::InvalidIntent(
                    "transceiver breakout must contain at least one connector face".into(),
                )
            }),
        PlaneEndpointUnit::Lane => transceiver.lane_count(catalog).map_err(|error| {
            TierError::InvalidIntent(format!("invalid transceiver breakout: {error}"))
        }),
    }
}

/// Number of logical endpoints exposed by one single-face connector.
pub fn connector_endpoint_multiplier(
    connector_type: &str,
    unit: PlaneEndpointUnit,
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> TierResult<u32> {
    match unit {
        PlaneEndpointUnit::Connector => Ok(1),
        PlaneEndpointUnit::Lane => catalog
            .get(connector_type)
            .ok_or_else(|| {
                TierError::InvalidIntent(format!(
                    "unknown connector type '{connector_type}' in lane-mode physical model"
                ))
            })?
            .active_pair_count()
            .map_err(|error| TierError::InvalidIntent(error.to_string())),
    }
}

/// Uniform electrical tx/rx pairs carried by each connector face.
///
/// Lane-granular panel routing currently requires uniform face widths and
/// therefore rejects heterogeneous breakout shapes explicitly.
pub fn transceiver_connector_pair_count(
    transceiver: &TransceiverDef,
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> TierResult<u32> {
    transceiver.validate(catalog).map_err(|error| {
        TierError::InvalidIntent(format!("invalid transceiver breakout: {error}"))
    })?;
    let mut pair_count = None;
    for group in &transceiver.breakout {
        let pairs = catalog
            .get(&group.connector)
            .ok_or_else(|| {
                TierError::InvalidIntent(format!("unknown connector type: {}", group.connector))
            })?
            .active_pair_count()
            .map_err(|error| TierError::InvalidIntent(error.to_string()))?;
        if let Some(expected) = pair_count {
            if expected != pairs {
                return Err(TierError::InvalidIntent(format!(
                    "lane endpoint mode requires uniform connector face widths; transceiver mixes {expected} and {pairs} electrical pairs"
                )));
            }
        }
        pair_count = Some(pairs);
    }
    pair_count.ok_or_else(|| {
        TierError::InvalidIntent("transceiver breakout must contain a connector face".into())
    })
}

/// Default connector catalog with standard connector types.
///
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_gbps_display_never_rounds() {
        for (bps, shown) in [
            (400_000_000_000, "400"),
            (2_500_000_000, "2.5"),
            (100_000_000, "0.1"),
            (5_000_000_000, "5"),
            (1, "0.000000001"),
        ] {
            assert_eq!(exact_gbps_display(bps), shown);
        }
    }

    #[test]
    fn transceiver_catalog_lookup_and_validate() {
        let connector_catalog = default_connector_catalog();

        // Build a transceiver catalog keyed by name
        let mut transceiver_catalog: BTreeMap<String, TransceiverDef> = BTreeMap::new();
        transceiver_catalog.insert(
            "OSFP-XD-800G".into(),
            TransceiverDef {
                form_factor: "OSFP-XD".into(),
                capacity_gbps: 800,
                breakout: vec![
                    BreakoutGroup {
                        connector: "Mpo8".into(),
                    },
                    BreakoutGroup {
                        connector: "Mpo8".into(),
                    },
                ],
            },
        );
        transceiver_catalog.insert(
            "QSFP-DD-400G".into(),
            TransceiverDef {
                form_factor: "QSFP-DD".into(),
                capacity_gbps: 400,
                breakout: vec![BreakoutGroup {
                    connector: "Mpo8".into(),
                }],
            },
        );

        // Look up by name and validate
        let osfp = transceiver_catalog.get("OSFP-XD-800G").unwrap();
        assert_eq!(osfp.form_factor, "OSFP-XD");
        assert_eq!(osfp.capacity_gbps, 800);
        assert_eq!(osfp.lane_count(&connector_catalog).unwrap(), 8);
        assert_eq!(
            lane_rate_for_connector_types(
                gbps_to_bps(osfp.capacity_gbps),
                &osfp.connector_types(),
                &connector_catalog,
            )
            .unwrap(),
            ExactBpsRate::new(100_000_000_000, 1).unwrap()
        );
        assert_eq!(osfp.breakout.len(), 2);
        osfp.validate(&connector_catalog)
            .expect("OSFP-XD-800G should validate");

        let qsfp = transceiver_catalog.get("QSFP-DD-400G").unwrap();
        assert_eq!(qsfp.form_factor, "QSFP-DD");
        assert_eq!(qsfp.lane_count(&connector_catalog).unwrap(), 4);
        qsfp.validate(&connector_catalog)
            .expect("QSFP-DD-400G should validate");

        // Verify missing key returns None
        assert!(transceiver_catalog.get("nonexistent").is_none());
    }

    #[test]
    fn non_integral_lane_rate_is_preserved() {
        let connector_catalog = default_connector_catalog();

        let tx = TransceiverDef {
            form_factor: "QSFP-DD".into(),
            capacity_gbps: 400,
            breakout: vec![BreakoutGroup {
                connector: "Mpo24".into(),
            }],
        };
        assert_eq!(tx.lane_count(&connector_catalog).unwrap(), 12);
        assert_eq!(
            lane_rate_for_connector_types(
                gbps_to_bps(tx.capacity_gbps),
                &tx.connector_types(),
                &connector_catalog,
            )
            .unwrap(),
            ExactBpsRate::new(100_000_000_000, 3).unwrap()
        );
    }

    /// RT-ARCH-766 F5: capacity is bit/s, so a 2.5 Gb/s LC optic is exact.
    #[test]
    fn lane_rate_for_connector_types_accepts_bit_per_second_capacity() {
        assert_eq!(
            lane_rate_for_connector_types(
                2_500_000_000,
                &["LcDuplex".to_string()],
                &default_connector_catalog(),
            )
            .unwrap(),
            ExactBpsRate::new(2_500_000_000, 1).unwrap()
        );
    }

    #[test]
    fn lane_rate_divides_capacity_by_pairs_across_every_connector_face() {
        let connector_catalog = default_connector_catalog();
        let tx = TransceiverDef {
            form_factor: "mixed-face".into(),
            capacity_gbps: 800,
            breakout: vec![
                BreakoutGroup {
                    connector: "Mpo8".into(),
                },
                BreakoutGroup {
                    connector: "Mpo12".into(),
                },
            ],
        };

        assert_eq!(tx.lane_count(&connector_catalog).unwrap(), 4 + 4);
        assert_eq!(
            lane_rate_for_connector_types(
                gbps_to_bps(tx.capacity_gbps),
                &tx.connector_types(),
                &connector_catalog,
            )
            .unwrap(),
            ExactBpsRate::new(100_000_000_000, 1).unwrap()
        );
        tx.validate(&connector_catalog)
            .expect("every connector face receives its exact pair-proportional capacity");
    }

    #[test]
    fn redundant_authored_lane_fields_are_rejected() {
        let err = serde_json::from_str::<TransceiverDef>(
            r#"{
"form_factor": "OSFP",
"capacity_gbps": 800,
"lanes": 99,
"lane_speed_gbps": 7,
"breakout": [{"connector": "Mpo8"}, {"connector": "Mpo8"}]
}"#,
        )
        .unwrap_err();

        assert!(
            err.to_string().contains("unknown field `lanes`"),
            "got: {err}"
        );

        let nested_err = serde_json::from_str::<TransceiverDef>(
            r#"{
"form_factor": "OSFP",
"capacity_gbps": 800,
"breakout": [{"connector": "Mpo8", "lanes": 99, "lane_speed_gbps": 7}]
}"#,
        )
        .unwrap_err();
        assert!(
            nested_err.to_string().contains("unknown field `lanes`"),
            "got: {nested_err}"
        );
    }

    #[test]
    fn validation_has_no_connector_face_speed_ceiling() {
        let tx = TransceiverDef {
            form_factor: "OSFP".into(),
            capacity_gbps: 800,
            breakout: vec![BreakoutGroup {
                connector: "Mpo8".into(),
            }],
        };
        tx.validate(&default_connector_catalog())
            .expect("connector geometry does not author a transceiver capacity ceiling");
    }

    #[test]
    fn validation_preserves_fractional_lane_rates_exactly() {
        let mut catalog = BTreeMap::new();
        catalog.insert(
            "three_pair".to_string(),
            ConnectorSpec {
                position_count: 6,
                active_pairs: vec![
                    ActiveTxRxPair {
                        tx_position: 0,
                        rx_position: 3,
                    },
                    ActiveTxRxPair {
                        tx_position: 1,
                        rx_position: 4,
                    },
                    ActiveTxRxPair {
                        tx_position: 2,
                        rx_position: 5,
                    },
                ],
                unused_positions: vec![],
            },
        );
        let tx = TransceiverDef {
            form_factor: "fractional-test".into(),
            capacity_gbps: 1,
            breakout: vec![BreakoutGroup {
                connector: "three_pair".into(),
            }],
        };

        assert_eq!(tx.lane_count(&catalog).unwrap(), 3);
        assert_eq!(
            lane_rate_for_connector_types(
                gbps_to_bps(tx.capacity_gbps),
                &tx.connector_types(),
                &catalog
            )
            .unwrap(),
            ExactBpsRate::new(1_000_000_000, 3).unwrap()
        );
        tx.validate(&catalog)
            .expect("one gigabit over three pairs is a valid exact rate");
    }
}
