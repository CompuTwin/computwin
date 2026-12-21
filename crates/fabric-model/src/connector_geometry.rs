//! Neutral physical connector geometry.
//!
//! Connector spelling and position capacity are input-model facts. They live
//! here so schema and materialization validation do not depend on a graph
//! format crate. GraphIR adapters convert this enum exhaustively at their own
//! boundary.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use anyhow::{bail, Result};
use serde::{Deserialize, Deserializer, Serialize};

/// Physical positions of one active transmit/receive pair: one transmit and
/// one receive position.
pub const ACTIVE_PAIR_POSITIONS: u16 = 2;

/// One ordered active transmit/receive pair on a connector face.
///
/// Positions are zero-based physical strand/contact positions. Optical pairs
/// always occupy two distinct positions; a future single-position electrical
/// pair requires a separately typed signal/medium model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveTxRxPair {
    pub tx_position: u8,
    pub rx_position: u8,
}

/// One canonical active profile for a physical connector spelling.
///
/// Every physical position is classified exactly once as part of one active
/// pair or as unused/reserved. The standard catalog intentionally supports one
/// profile per spelling; alternate profiles require a distinct identity that
/// is retained through every persisted layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorSpec {
    /// Total physical strand/contact positions.
    pub position_count: u8,
    /// Ordered active transmit/receive pairs.
    pub active_pairs: Vec<ActiveTxRxPair>,
    /// Ordered physical positions unused by this canonical profile.
    pub unused_positions: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectorSpecWire {
    position_count: u8,
    active_pairs: Vec<ActiveTxRxPair>,
    unused_positions: Vec<u8>,
}

impl<'de> Deserialize<'de> for ConnectorSpec {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ConnectorSpecWire::deserialize(deserializer)?;
        let spec = Self {
            position_count: wire.position_count,
            active_pairs: wire.active_pairs,
            unused_positions: wire.unused_positions,
        };
        spec.check().map_err(serde::de::Error::custom)?;
        Ok(spec)
    }
}

/// One typed defect in a connector profile's physical position classification.
///
/// Same-process capability admission ([`CheckedConnectorCatalog`]) and strict
/// persisted deserialization of [`ConnectorSpec`] both report this class, so
/// an invalid profile is rejected for the same typed reason whether or not it
/// crossed a serialization boundary (RT-ARCH-104 outcome 6).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConnectorProfileDefect {
    #[error("connector must expose at least one physical position")]
    NoPositions,
    #[error(
        "active pair {pair_index} uses position {position} for both tx and rx; \
         single-position signaling requires an explicit signal/medium profile"
    )]
    SharedTxRxPosition { pair_index: usize, position: u8 },
    #[error(
        "active pair {pair_index} {direction} position {position} is outside connector \
         capacity {capacity}"
    )]
    ActivePositionOutOfRange {
        pair_index: usize,
        direction: &'static str,
        position: u8,
        capacity: u8,
    },
    #[error("unused connector position {position} is outside connector capacity {capacity}")]
    UnusedPositionOutOfRange { position: u8, capacity: u8 },
    #[error("connector position {position} is classified more than once")]
    DuplicatePosition { position: u8 },
    #[error("connector physical position {position} is unclassified")]
    UnclassifiedPosition { position: u8 },
}

impl ConnectorSpec {
    /// Typed exhaustive, non-overlapping physical position classification.
    pub fn check(&self) -> std::result::Result<(), ConnectorProfileDefect> {
        if self.position_count == 0 {
            return Err(ConnectorProfileDefect::NoPositions);
        }
        let mut classified = vec![false; usize::from(self.position_count)];
        for (pair_index, pair) in self.active_pairs.iter().enumerate() {
            if pair.tx_position == pair.rx_position {
                return Err(ConnectorProfileDefect::SharedTxRxPosition {
                    pair_index,
                    position: pair.tx_position,
                });
            }
            for (direction, position) in [("tx", pair.tx_position), ("rx", pair.rx_position)] {
                let Some(slot) = classified.get_mut(usize::from(position)) else {
                    return Err(ConnectorProfileDefect::ActivePositionOutOfRange {
                        pair_index,
                        direction,
                        position,
                        capacity: self.position_count,
                    });
                };
                if std::mem::replace(slot, true) {
                    return Err(ConnectorProfileDefect::DuplicatePosition { position });
                }
            }
        }
        for &position in &self.unused_positions {
            let Some(slot) = classified.get_mut(usize::from(position)) else {
                return Err(ConnectorProfileDefect::UnusedPositionOutOfRange {
                    position,
                    capacity: self.position_count,
                });
            };
            if std::mem::replace(slot, true) {
                return Err(ConnectorProfileDefect::DuplicatePosition { position });
            }
        }
        if let Some(position) = classified.iter().position(|classified| !classified) {
            return Err(ConnectorProfileDefect::UnclassifiedPosition {
                position: u8::try_from(position).expect("position is below a u8 capacity"),
            });
        }
        Ok(())
    }

    /// Validate exhaustive, non-overlapping physical position classification.
    pub fn validate(&self) -> Result<()> {
        self.check()?;
        Ok(())
    }

    /// Physical positions one logical lane of this connector carries.
    ///
    /// A single-lane cable carries the whole shell. A lane-grouped cable has
    /// one lane per active transmit/receive pair, and each lane carries
    /// exactly that pair's [`ACTIVE_PAIR_POSITIONS`]; unused shell positions
    /// belong to no lane. Any other lane count does not fit this profile.
    pub fn lane_positions(&self, lanes: usize) -> Result<u16> {
        self.validate()?;
        match lanes {
            1 => Ok(u16::from(self.position_count)),
            lanes if lanes == self.active_pairs.len() => Ok(ACTIVE_PAIR_POSITIONS),
            lanes => bail!(
                "{lanes} lanes do not fit a connector with {} active transmit/receive pairs; \
                 a lane-grouped cable carries one lane per active pair",
                self.active_pairs.len()
            ),
        }
    }

    /// Exact active transmit/receive-pair count.
    ///
    /// Zero is valid for a physical-only shell such as Simplex. Optic
    /// construction rejects a face population whose total is zero.
    pub fn active_pair_count(&self) -> Result<u32> {
        self.validate()?;
        u32::try_from(self.active_pairs.len())
            .map_err(|_| anyhow::anyhow!("connector active pair count overflows u32"))
    }
}

/// Positive reduced exact lane rate in bit/s per active pair (RT-ARCH-766).
///
/// `denominator_pairs` is the denominator of the reduced rational rate, not
/// the connector's physical active-pair cardinality. For example, 800 Gbps
/// divided across eight active pairs is stored as `100_000_000_000 / 1`, and
/// 2.5 Gb/s over one pair stays exact; the authoritative
/// pair count remains a separate connector/profile fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExactBpsRate {
    numerator_bps: u64,
    denominator_pairs: u64,
}

impl ExactBpsRate {
    /// Construct and reduce an exact positive ratio.
    pub fn new(numerator: u64, denominator: u64) -> Result<Self> {
        if numerator == 0 {
            bail!("exact bit/s rate numerator must be positive");
        }
        if denominator == 0 {
            bail!("exact bit/s rate denominator must be positive");
        }
        let divisor = gcd_u64(numerator, denominator);
        Ok(Self {
            numerator_bps: numerator / divisor,
            denominator_pairs: denominator / divisor,
        })
    }

    /// Derive and reduce aggregate capacity divided by active-pair count.
    pub fn from_capacity_and_active_pair_count(
        capacity_bps: u64,
        active_pair_count: u64,
    ) -> Result<Self> {
        Self::new(capacity_bps, active_pair_count)
    }

    /// Reduced numerator measured in bit/s.
    pub const fn numerator_bps(self) -> u64 {
        self.numerator_bps
    }

    /// Reduced rational denominator, not physical active-pair cardinality.
    pub const fn denominator_pairs(self) -> u64 {
        self.denominator_pairs
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExactBpsRateWire {
    numerator_bps: u64,
    denominator_pairs: u64,
}

impl<'de> Deserialize<'de> for ExactBpsRate {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ExactBpsRateWire::deserialize(deserializer)?;
        let rate = Self::new(wire.numerator_bps, wire.denominator_pairs)
            .map_err(serde::de::Error::custom)?;
        if rate.numerator_bps != wire.numerator_bps
            || rate.denominator_pairs != wire.denominator_pairs
        {
            return Err(serde::de::Error::custom(
                "exact bit/s rate must be serialized in reduced canonical form",
            ));
        }
        Ok(rate)
    }
}

impl fmt::Display for ExactBpsRate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.denominator_pairs == 1 {
            write!(formatter, "{}", self.numerator_bps)
        } else {
            write!(
                formatter,
                "{}/{}",
                self.numerator_bps, self.denominator_pairs
            )
        }
    }
}

fn gcd_u64(mut lhs: u64, mut rhs: u64) -> u64 {
    while rhs != 0 {
        let remainder = lhs % rhs;
        lhs = rhs;
        rhs = remainder;
    }
    lhs
}

/// A supported physical connector shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectorType {
    Simplex,
    LcDuplex,
    Cs,
    Mdc,
    Sn,
    Mpo8,
    Mpo12,
    Mpo16,
    Mmc16,
    Mpo24,
    Mpo32,
    Custom(u8),
}

impl ConnectorType {
    /// Exact number of strand-end positions exposed by one connector face.
    pub const fn position_count(self) -> u8 {
        match self {
            Self::Simplex => 1,
            Self::LcDuplex | Self::Cs | Self::Mdc | Self::Sn => 2,
            Self::Mpo8 => 8,
            Self::Mpo12 => 12,
            Self::Mpo16 | Self::Mmc16 => 16,
            Self::Mpo24 => 24,
            Self::Mpo32 => 32,
            Self::Custom(count) => count,
        }
    }

    /// Canonical standard-catalog profile name, if this is not a custom shell.
    pub const fn standard_profile_name(self) -> Option<&'static str> {
        match self {
            Self::Simplex => Some("Simplex"),
            Self::LcDuplex => Some("LcDuplex"),
            Self::Cs => Some("Cs"),
            Self::Mdc => Some("Mdc"),
            Self::Sn => Some("Sn"),
            Self::Mpo8 => Some("Mpo8"),
            Self::Mpo12 => Some("Mpo12"),
            Self::Mpo16 => Some("Mpo16"),
            Self::Mmc16 => Some("Mmc16"),
            Self::Mpo24 => Some("Mpo24"),
            Self::Mpo32 => Some("Mpo32"),
            Self::Custom(_) => None,
        }
    }
}

fn profile(
    position_count: u8,
    active_pairs: &[(u8, u8)],
    unused_positions: &[u8],
) -> ConnectorSpec {
    ConnectorSpec {
        position_count,
        active_pairs: active_pairs
            .iter()
            .map(|&(tx_position, rx_position)| ActiveTxRxPair {
                tx_position,
                rx_position,
            })
            .collect(),
        unused_positions: unused_positions.to_vec(),
    }
}

const NO_PAIRS: &[(u8, u8)] = &[];
const NO_UNUSED_POSITIONS: &[u8] = &[];
const SINGLE_UNUSED_POSITION: &[u8] = &[0];
const DUPLEX_PAIRS: &[(u8, u8)] = &[(0, 1)];
const MPO8_PAIRS: &[(u8, u8)] = &[(0, 4), (1, 5), (2, 6), (3, 7)];
const MPO12_PAIRS: &[(u8, u8)] = &[(0, 8), (1, 9), (2, 10), (3, 11)];
const MPO12_UNUSED_POSITIONS: &[u8] = &[4, 5, 6, 7];
const MPO16_PAIRS: &[(u8, u8)] = &[
    (0, 8),
    (1, 9),
    (2, 10),
    (3, 11),
    (4, 12),
    (5, 13),
    (6, 14),
    (7, 15),
];
const MPO24_PAIRS: &[(u8, u8)] = &[
    (0, 12),
    (1, 13),
    (2, 14),
    (3, 15),
    (4, 16),
    (5, 17),
    (6, 18),
    (7, 19),
    (8, 20),
    (9, 21),
    (10, 22),
    (11, 23),
];
const MPO32_PAIRS: &[(u8, u8)] = &[
    (0, 16),
    (1, 17),
    (2, 18),
    (3, 19),
    (4, 20),
    (5, 21),
    (6, 22),
    (7, 23),
    (8, 24),
    (9, 25),
    (10, 26),
    (11, 27),
    (12, 28),
    (13, 29),
    (14, 30),
    (15, 31),
];

fn standard_profile_parts(
    connector_type: ConnectorType,
) -> Option<(&'static [(u8, u8)], &'static [u8])> {
    Some(match connector_type {
        ConnectorType::Simplex => (NO_PAIRS, SINGLE_UNUSED_POSITION),
        ConnectorType::LcDuplex | ConnectorType::Cs | ConnectorType::Mdc | ConnectorType::Sn => {
            (DUPLEX_PAIRS, NO_UNUSED_POSITIONS)
        }
        ConnectorType::Mpo8 => (MPO8_PAIRS, NO_UNUSED_POSITIONS),
        ConnectorType::Mpo12 => (MPO12_PAIRS, MPO12_UNUSED_POSITIONS),
        ConnectorType::Mpo16 | ConnectorType::Mmc16 => (MPO16_PAIRS, NO_UNUSED_POSITIONS),
        ConnectorType::Mpo24 => (MPO24_PAIRS, NO_UNUSED_POSITIONS),
        ConnectorType::Mpo32 => (MPO32_PAIRS, NO_UNUSED_POSITIONS),
        ConnectorType::Custom(_) => return None,
    })
}

/// Canonical active profile for one standard connector shell.
///
/// Custom position-only shells intentionally return `None`: their spelling
/// carries no active-pair evidence.
pub fn standard_connector_profile(connector_type: ConnectorType) -> Option<ConnectorSpec> {
    let (active_pairs, unused_positions) = standard_profile_parts(connector_type)?;
    Some(profile(
        connector_type.position_count(),
        active_pairs,
        unused_positions,
    ))
}

/// Allocation-free canonical active-pair count for a standard connector.
pub fn standard_connector_active_pair_count(connector_type: ConnectorType) -> Option<u32> {
    standard_profile_parts(connector_type).map(|(active_pairs, _)| {
        u32::try_from(active_pairs.len()).expect("standard connector active-pair count fits u32")
    })
}

/// Allocation-free canonical active pair at one logical lane ordinal.
pub fn standard_connector_active_pair(
    connector_type: ConnectorType,
    lane_ordinal: u32,
) -> Option<ActiveTxRxPair> {
    let (active_pairs, _) = standard_profile_parts(connector_type)?;
    let &(tx_position, rx_position) = active_pairs.get(lane_ordinal as usize)?;
    Some(ActiveTxRxPair {
        tx_position,
        rx_position,
    })
}

/// Complete canonical standard connector profile catalog.
///
/// This raw map is unchecked. Product composition roots select the built-in
/// catalog through [`CheckedConnectorCatalog::select_builtin`]; RT-ARCH-104's
/// source-boundary ratchet tracks every remaining production use.
pub fn default_connector_catalog() -> BTreeMap<String, ConnectorSpec> {
    builtin_connector_profiles()
}

/// The connector-catalog capability schema; any other token is rejected.
pub const CONNECTOR_CATALOG_CAPABILITY_SCHEMA: &str = "computwin.connector-catalog-capability/v1";

/// How a composition root selected its connector catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorCatalogSelection {
    /// The complete built-in standard catalog.
    BuiltIn,
    /// A complete catalog supplied explicitly by the caller.
    Explicit,
}

/// Failure to admit a complete connector catalog as a checked capability.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConnectorCatalogAdmissionError {
    #[error("connector catalog profile {connector_type:?} is invalid: {defect}")]
    InvalidProfile {
        connector_type: String,
        defect: ConnectorProfileDefect,
    },
    #[error("{}", crate::format_id::unsupported_format(
        "connector catalog capability",
        .schema,
        CONNECTOR_CATALOG_CAPABILITY_SCHEMA
    ))]
    UnsupportedSchema { schema: String },
}

/// Immutable, validated connector catalog selected once at a composition root
/// (RT-ARCH-104 outcome 1).
///
/// The only constructors validate every profile, including profiles no intent
/// references, before returning. The fields are private, so a below-root
/// layer cannot mint or mutate a capability; it can only borrow the exact
/// profiles the root admitted. The canonical digest is bound by
/// `fabric-trust` (the single digest owner) when it seals this capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedConnectorCatalog {
    selection: ConnectorCatalogSelection,
    profiles: BTreeMap<String, ConnectorSpec>,
    /// The design-authored entries the profiles were extended with (RT-ARCH-740); they carry
    /// the mating and contact facts a profile does not. Empty for the other selections.
    authored: Vec<crate::authored_connectors::AuthoredConnector>,
}

impl CheckedConnectorCatalog {
    /// Select and validate the complete built-in standard catalog.
    pub fn select_builtin() -> Result<Self, ConnectorCatalogAdmissionError> {
        Self::admit(
            ConnectorCatalogSelection::BuiltIn,
            builtin_connector_profiles(),
        )
    }

    /// Admit a complete caller-supplied catalog, validating every profile.
    pub fn select_explicit(
        profiles: BTreeMap<String, ConnectorSpec>,
    ) -> Result<Self, ConnectorCatalogAdmissionError> {
        Self::admit(ConnectorCatalogSelection::Explicit, profiles)
    }

    /// Admit the built-in catalog extended by design-authored entries: a complete explicit
    /// catalog that remembers the entries it was extended with. The caller has checked the
    /// entries against the built-in names (`authored_connectors::design_connector_catalog`).
    pub(crate) fn select_extended(
        profiles: BTreeMap<String, ConnectorSpec>,
        authored: Vec<crate::authored_connectors::AuthoredConnector>,
    ) -> Result<Self, ConnectorCatalogAdmissionError> {
        let mut catalog = Self::select_explicit(profiles)?;
        catalog.authored = authored;
        Ok(catalog)
    }

    /// The design-authored entries this catalog extends the built-in catalog with.
    pub fn authored(&self) -> &[crate::authored_connectors::AuthoredConnector] {
        &self.authored
    }

    /// Whether two connector spellings mate (see `authored_connectors::connectors_mate`).
    pub fn connectors_mate(&self, a: &str, b: &str) -> bool {
        crate::authored_connectors::connectors_mate(&self.authored, a, b)
    }

    /// Whether a spelling mates its own spelling (see `authored_connectors::mates_itself`).
    pub fn mates_itself(&self, id: &str) -> bool {
        crate::authored_connectors::mates_itself(&self.authored, id)
    }

    /// How two connector spellings meet (see `authored_connectors::mating`).
    pub fn mating(&self, a: &str, b: &str) -> crate::authored_connectors::Mating {
        crate::authored_connectors::mating(&self.authored, a, b)
    }

    /// The contact on which two listed mates disagree, when they do (see
    /// `authored_connectors::contact_disagreement`).
    pub fn contact_disagreement(&self, a: &str, b: &str) -> Option<String> {
        crate::authored_connectors::contact_disagreement(&self.authored, a, b)
    }

    /// Whether `connector` is electrical: a sourced built-in cage or an authored electrical entry.
    pub fn is_electrical(&self, connector: &str) -> bool {
        crate::authored_connectors::is_electrical_connector(&self.authored, connector)
    }

    /// The position profile of an electrical connector: a sourced built-in cage (from its
    /// cited contact table) or an entry the design authored as electrical (RT-ARCH-740). The
    /// one answer for every place copper meets a connector; anything else fails by name, as a
    /// citation gap for a spelling no electrical catalog holds.
    pub fn electrical_profile(&self, connector: &str) -> Result<ConnectorSpec, String> {
        match crate::electrical_contacts::electrical_connector(connector) {
            Ok(entry) => Ok(entry.profile()),
            Err(gap) => match self.profiles.get(connector) {
                Some(profile) if self.is_electrical(connector) => Ok(profile.clone()),
                _ => Err(gap),
            },
        }
    }

    /// Whether `connector` is the cage of a port-capacity partition of `form_factor`: a sourced
    /// cage names its form factors; an authored electrical entry is the cage of the form factor
    /// spelled like itself.
    pub fn is_cage_of(&self, connector: &str, form_factor: &str) -> bool {
        match crate::electrical_contacts::electrical_connector(connector) {
            Ok(entry) => entry.form_factors.contains(&form_factor),
            Err(_) => connector == form_factor && self.is_electrical(connector),
        }
    }

    /// Accept a recorded capability schema: only [`CONNECTOR_CATALOG_CAPABILITY_SCHEMA`].
    pub fn admit_recorded_schema(value: &str) -> Result<(), ConnectorCatalogAdmissionError> {
        if value == CONNECTOR_CATALOG_CAPABILITY_SCHEMA {
            Ok(())
        } else {
            Err(ConnectorCatalogAdmissionError::UnsupportedSchema {
                schema: value.to_string(),
            })
        }
    }

    fn admit(
        selection: ConnectorCatalogSelection,
        profiles: BTreeMap<String, ConnectorSpec>,
    ) -> Result<Self, ConnectorCatalogAdmissionError> {
        Self::admit_recorded_schema(CONNECTOR_CATALOG_CAPABILITY_SCHEMA)?;
        for (connector_type, profile) in &profiles {
            profile
                .check()
                .map_err(|defect| ConnectorCatalogAdmissionError::InvalidProfile {
                    connector_type: connector_type.clone(),
                    defect,
                })?;
        }
        Ok(Self {
            selection,
            profiles,
            authored: Vec::new(),
        })
    }

    /// Versioned capability schema identity.
    pub fn schema(&self) -> &'static str {
        CONNECTOR_CATALOG_CAPABILITY_SCHEMA
    }

    /// How the root selected this catalog.
    pub fn selection(&self) -> ConnectorCatalogSelection {
        self.selection
    }

    /// Exact admitted profiles.
    pub fn profiles(&self) -> &BTreeMap<String, ConnectorSpec> {
        &self.profiles
    }

    /// One admitted profile by exact connector spelling.
    pub fn get(&self, connector_type: &str) -> Option<&ConnectorSpec> {
        self.profiles.get(connector_type)
    }

    /// Release the exact admitted profiles.
    pub fn into_profiles(self) -> BTreeMap<String, ConnectorSpec> {
        self.profiles
    }
}

/// The built-in catalog: the neutral optical shells plus the sourced
/// electrical cage contact profiles (RT-ARCH-105 schema 2, RT-ARCH-766).
/// Unsourced electrical connectors (citation gaps) stay absent.
fn builtin_connector_profiles() -> BTreeMap<String, ConnectorSpec> {
    let mut profiles = optical_connector_profiles();
    profiles.extend(crate::electrical_contacts::electrical_contact_catalog());
    // TE Connectivity 133167-E, drawing ENG_CD_133167-E_A1, retrieved 2026-12-21.
    // https://www.te.com/en/product-133167-E.html — RJ45 8P8C. Survey geometry only.
    // No contacts assigned to directional optical TX/RX pairs or breakout lanes.
    profiles.insert(
        "RJ45".into(),
        ConnectorSpec {
            position_count: 8,
            active_pairs: vec![],
            unused_positions: (0..8).collect(),
        },
    );
    profiles
}

fn optical_connector_profiles() -> BTreeMap<String, ConnectorSpec> {
    [
        ConnectorType::Simplex,
        ConnectorType::LcDuplex,
        ConnectorType::Cs,
        ConnectorType::Mdc,
        ConnectorType::Sn,
        ConnectorType::Mpo8,
        ConnectorType::Mpo12,
        ConnectorType::Mpo16,
        ConnectorType::Mmc16,
        ConnectorType::Mpo24,
        ConnectorType::Mpo32,
    ]
    .into_iter()
    .map(|connector_type| {
        let name = connector_type
            .standard_profile_name()
            .expect("standard connector has a canonical profile");
        let profile = standard_connector_profile(connector_type)
            .expect("standard connector has a canonical profile");
        debug_assert!(profile.validate().is_ok());
        (name.to_string(), profile)
    })
    .collect()
}

/// Physical position count of a persisted or imported connector spelling.
///
/// This is the tolerant lookup for consumers of already-built models: an
/// exact catalog key wins; otherwise a standard alias (`LC`, `MPO-12`) maps
/// to its canonical profile name in the same catalog, and a position-only
/// `customN`/`strandsN` shell gives N. Lowering never uses it: authored
/// spellings resolve strictly to catalog keys there.
pub fn connector_position_count(
    catalog: &BTreeMap<String, ConnectorSpec>,
    connector_type: &str,
) -> Result<u8, UnknownConnectorType> {
    if let Some(profile) = catalog.get(connector_type) {
        return Ok(profile.position_count);
    }
    let unknown = || UnknownConnectorType {
        authored: connector_type.to_owned(),
    };
    match connector_type.parse::<ConnectorType>()? {
        ConnectorType::Custom(positions) => Ok(positions),
        standard => standard
            .standard_profile_name()
            .and_then(|name| catalog.get(name))
            .map(|profile| profile.position_count)
            .ok_or_else(unknown),
    }
}

/// A connector spelling absent from the neutral connector catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownConnectorType {
    authored: String,
}

impl UnknownConnectorType {
    pub fn authored(&self) -> &str {
        &self.authored
    }
}

impl fmt::Display for UnknownConnectorType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown connector type '{}'", self.authored)
    }
}

impl std::error::Error for UnknownConnectorType {}

impl FromStr for ConnectorType {
    type Err = UnknownConnectorType;

    fn from_str(authored: &str) -> Result<Self, Self::Err> {
        let normalized = authored.to_uppercase().replace(['-', '_'], "");
        let connector = match normalized.as_str() {
            "SIMPLEX" | "FC" | "SC" => Some(Self::Simplex),
            "LC" | "LCDUPLEX" | "DUPLEX" => Some(Self::LcDuplex),
            "CS" | "COMPACTSIMPLEX" => Some(Self::Cs),
            "MDC" | "MINIDUPLEX" => Some(Self::Mdc),
            "SN" | "SINGLENANO" | "SNNANO" => Some(Self::Sn),
            "MPO8" | "MTP8" => Some(Self::Mpo8),
            "MPO12" | "MTP12" => Some(Self::Mpo12),
            "MPO16" | "MTP16" => Some(Self::Mpo16),
            "MMC16" => Some(Self::Mmc16),
            "MPO24" | "MTP24" => Some(Self::Mpo24),
            "MPO32" | "MTP32" => Some(Self::Mpo32),
            _ => ["CUSTOM", "STRANDS"].into_iter().find_map(|prefix| {
                let raw = normalized.strip_prefix(prefix)?;
                let count = raw.parse::<u8>().ok()?;
                (count > 0).then_some(Self::Custom(count))
            }),
        };
        connector.ok_or_else(|| UnknownConnectorType {
            authored: authored.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RT-ARCH-766 F5: a 2.5 Gb/s single-pair optic has an exact lane rate.
    #[test]
    fn exact_bps_rate_reduces_sub_gigabit_capacity() {
        assert_eq!(
            ExactBpsRate::from_capacity_and_active_pair_count(2_500_000_000, 1).unwrap(),
            ExactBpsRate::new(10_000_000_000, 4).unwrap()
        );
        assert_eq!(
            ExactBpsRate::new(10_000_000_000, 4)
                .unwrap()
                .numerator_bps(),
            2_500_000_000
        );
        assert!(ExactBpsRate::new(0, 1).is_err());
        assert!(ExactBpsRate::new(1, 0).is_err());
    }

    #[test]
    fn standard_aliases_and_custom_shapes_have_exact_position_counts() {
        for (authored, expected) in [
            ("FC", 1),
            ("LC_Duplex", 2),
            ("compact-simplex", 2),
            ("mini_duplex", 2),
            ("sn_nano", 2),
            ("MTP8", 8),
            ("MPO-12", 12),
            ("MPO16", 16),
            ("MMC-16", 16),
            ("MPO24", 24),
            ("MPO32", 32),
            ("Strands48", 48),
        ] {
            assert_eq!(
                authored.parse::<ConnectorType>().unwrap().position_count(),
                expected,
                "{authored}"
            );
        }
    }

    #[test]
    fn lane_positions_is_whole_shell_for_one_lane_and_one_pair_per_lane() {
        let catalog = default_connector_catalog();
        let lane_positions = |name: &str, lanes| catalog[name].lane_positions(lanes);
        assert_eq!(lane_positions("Mpo12", 1).unwrap(), 12);
        assert_eq!(lane_positions("Mpo12", 4).unwrap(), 2);
        assert_eq!(lane_positions("Mpo8", 4).unwrap(), 2);
        assert_eq!(lane_positions("Mpo16", 8).unwrap(), 2);
        assert_eq!(lane_positions("LcDuplex", 1).unwrap(), 2);
        assert_eq!(lane_positions("Simplex", 1).unwrap(), 1);
        let error = lane_positions("Mpo12", 2).unwrap_err().to_string();
        assert!(error.contains("4 active transmit/receive pairs"), "{error}");
    }

    #[test]
    fn builtin_catalog_includes_sourced_electrical_profiles() {
        let catalog = CheckedConnectorCatalog::select_builtin().unwrap();
        for (name, positions, pairs) in [
            ("Osfp", 16, 8),
            ("Qsfp", 8, 4),
            ("QsfpDd", 16, 8),
            ("Sfp", 2, 1),
        ] {
            let profile = catalog.get(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(
                (profile.position_count, profile.active_pairs.len()),
                (positions, pairs),
                "{name}"
            );
        }
        assert!(catalog.get("OsfpXd").is_none());
        for (name, profile) in catalog.profiles() {
            profile
                .check()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }

    #[test]
    fn connector_position_count_resolves_catalog_aliases_and_custom_shells() {
        let catalog = default_connector_catalog();
        for (authored, expected) in [
            ("LcDuplex", 2),
            ("LC", 2),
            ("MPO-12", 12),
            ("Strands48", 48),
            ("Osfp", 16),
        ] {
            assert_eq!(
                connector_position_count(&catalog, authored),
                Ok(expected),
                "{authored}"
            );
        }
        for unknown in ["OsfpXd", "Bogus"] {
            assert!(
                connector_position_count(&catalog, unknown).is_err(),
                "{unknown}"
            );
        }
        let mut without = catalog.clone();
        without.remove("Mpo12");
        assert!(connector_position_count(&without, "MPO-12").is_err());
    }

    #[test]
    fn unknown_and_zero_capacity_custom_connectors_fail_closed() {
        for authored in ["", "unknown", "custom0", "strands256"] {
            assert!(
                authored.parse::<ConnectorType>().is_err(),
                "{authored} must not acquire an inferred shape"
            );
        }
    }

    #[test]
    fn the_connector_catalog_capability_schema_is_v1_and_any_other_is_rejected() {
        assert_eq!(
            CONNECTOR_CATALOG_CAPABILITY_SCHEMA,
            "computwin.connector-catalog-capability/v1"
        );
        let catalog = CheckedConnectorCatalog::select_builtin().expect("v1 catalog");
        assert_eq!(catalog.schema(), CONNECTOR_CATALOG_CAPABILITY_SCHEMA);
        CheckedConnectorCatalog::admit_recorded_schema(CONNECTOR_CATALOG_CAPABILITY_SCHEMA)
            .expect("v1 schema");
        for other in [
            "computwin.connector-catalog-capability/v2",
            "computwin.connector-catalog-capability/v0",
            "racktwin.connector-catalog-capability/v1",
            "",
        ] {
            let error = CheckedConnectorCatalog::admit_recorded_schema(other)
                .expect_err("another schema must be rejected");
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported connector catalog capability format: found {other}, accepted \
                     computwin.connector-catalog-capability/v1"
                )
            );
        }
    }
}
