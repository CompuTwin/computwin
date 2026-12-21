//! Declarative obligations and semantic property registry; no interpreter drivers.
use serde::{Deserialize, Serialize};

/// A required constraint collection is empty in this elaborated candidate.
/// Resolution may exclude this candidate; it must not mistake this for an
/// unsupported property, malformed script or evaluator resource failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingRequiredTarget(pub crate::constraint_diagnostics::ConstraintFailure);
impl std::fmt::Display for MissingRequiredTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for MissingRequiredTarget {}

/// Two valid hard assignments disagree on the same known candidate object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictingRequirements(pub crate::constraint_diagnostics::ConstraintFailure);
impl std::fmt::Display for ConflictingRequirements {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for ConflictingRequirements {}

/// A constraint script addressed the whole design (an object query outside a `current_block`
/// body, or an isolation contract) in an evaluation that has only the block structure. That is
/// not a fault of the design: the design is not composed per module (RT-ARCH-833 piece R5a).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlocksOnlyRefusal(pub crate::constraint_diagnostics::ConstraintFailure);
impl std::fmt::Display for BlocksOnlyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for BlocksOnlyRefusal {}

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Cell,
    Port,
    Pin,
    Net,
    Domain,
    /// An authored plane: a named set of failure elements (RT-ARCH-742).
    Plane,
    /// An authored plane contract over a set of planes (RT-ARCH-742).
    Contract,
    /// An authored wiring rule: the intended port pairing of two tiers (RT-ARCH-812).
    WiringRule,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ConstraintValue {
    Unsigned(u64),
    /// Canonically reduced positive ratio; no floating-point conversion.
    Ratio {
        numerator: u64,
        denominator: u64,
    },
    /// Exact signed millimeter coordinates, projected to meters only by consumers.
    PositionMm {
        coordinates: [i64; 3],
    },
    /// Exact signed nanometer coordinates (RT-ARCH-797), authored as decimal
    /// millimeters such as `12.8375` and projected to meters only by consumers.
    PositionNm {
        coordinates_nm: [i64; 3],
    },
    /// Placement of a part on its board (RT-ARCH-812): exact nanometers, exact micro-degrees and
    /// the side, `top` or `bottom`.
    Placement {
        x_nm: i64,
        y_nm: i64,
        rotation_udeg: i64,
        side: String,
    },
    /// A turn about the vertical axis in exact micro-degrees, counter-clockwise seen from above
    /// (RT-ARCH-814 step 4b.3c), authored as decimal degrees such as `22.5`.
    RotationUdeg {
        rotation_udeg: i64,
    },
    /// Where a cell's own `+x` and `+y` axes point, in the frame of the authoring block
    /// (RT-ARCH-820 stage a). A component `[a, b]` is the exact number `a + b * phi`, `phi` the
    /// golden ratio; the pair is checked orthogonal by the engine, never adjusted.
    OrientationAxes {
        x_axis: [[i64; 2]; 3],
        y_axis: [[i64; 2]; 3],
    },
    Text(String),
    Alternatives(Vec<String>),
    /// Exact canonical cells resolved from a typed Tcl collection.
    PinReferences {
        pins: Vec<String>,
    },
    CellReferences {
        cells: Vec<String>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintObject {
    pub path: String,
    pub kind: ObjectKind,
    pub facts: BTreeMap<String, ConstraintValue>,
    pub defaults: BTreeMap<String, ConstraintValue>,
    pub configurable: BTreeSet<String>,
}
impl ConstraintObject {
    pub fn new(path: impl Into<String>, kind: ObjectKind) -> Self {
        Self {
            path: path.into(),
            kind,
            facts: BTreeMap::new(),
            defaults: BTreeMap::new(),
            configurable: BTreeSet::new(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintScript {
    pub path: String,
    pub source: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ConstraintProperty {
    RackU,
    SiblingOrder,
    PositionMm,
    /// The turn of a placement frame about the vertical axis, in degrees (RT-ARCH-814 step 4b.3c).
    RotationDeg,
    ConnectorPositionMm,
    RoutePolicy,
    RouteSegments,
    Row,
    PhysicalPort,
    /// Exact configured line rate in bit/s; this is not minimum bandwidth.
    RequireRateBps,
    /// Inclusive minimum configured rate on each selected physical cable.
    MinRateBps,
    BandwidthDownlinks,
    BandwidthUplinks,
    MaxOversubscription,
    /// Authored cell instances whose declared netlist ports are aggregate
    /// downlink members (RT-ARCH-124); membership is never inferred from names.
    BandwidthDownlinkCells,
    /// Authored cell instances whose declared netlist ports are aggregate
    /// uplink members (RT-ARCH-124).
    BandwidthUplinkCells,
    RequireMode,
    AllowedCableStock,
    MaxLengthMm,
    ReachabilityTerminals,
    /// Require a checked proof of domain connectivity under this many physical cable failures.
    ProveCableFailures,
    MaxHopCount,
    PowerMembers,
    MaxPowerMilliwatts,
    /// Hard set of permitted ordered pathway-segment routes for one Cable cell.
    RequiredRoute,
    /// Explicit members of one plane (RT-ARCH-742): switches, cables, assemblies, lanes,
    /// crossbars and racks. Repeated assignments accumulate.
    PlaneElements,
    /// Derive one plane's members from one network domain (RT-ARCH-742).
    PlaneFromDomain,
    /// The planes one contract judges (RT-ARCH-742).
    ContractPlanes,
    /// Element kinds that must be disjoint between the planes of one contract.
    ContractDisjoint,
    /// Elements exempt from the contract's disjointness. Repeated assignments accumulate.
    ContractAllowShared,
    /// `error` (default) rejects a contract violation; `warning` accepts it and reports the
    /// finding.
    ContractSeverity,
    /// `true` judges endpoint-local elements like any other; `false` (default) exempts them.
    ContractJudgeEndpointLocal,
    /// Every judged endpoint pair is connected in at least this many planes (k).
    ContractMinPlanes,
    /// Removing any single element loses at most this many planes for any pair (m).
    ContractMaxPlanesLost,
    /// The endpoint cells whose pairs the contract judges; default every endpoint a plane serves.
    ContractEndpoints,
    /// Element kinds whose single failures are enumerated.
    ContractFailureKinds,
    /// The from-port set of one wiring rule (RT-ARCH-812): pins of switch or computer ports.
    WiringFrom,
    /// The to-port set of one wiring rule.
    WiringTo,
    /// `full_bipartite`, `one_to_one` or `explicit`.
    WiringPattern,
    /// Integer expressions mapping a from port to its to port; see the pattern.
    WiringMap,
    /// Alternating from and to pins of an `explicit` wiring rule.
    WiringPairs,
    /// `error` (default) rejects a wiring mismatch; `warning` accepts and lists it.
    WiringSeverity,
    PreferredMode,
    PreferredCableStock,
    AllowedDevices,
    PreferredDevice,
    /// Ordered permitted routes of one Cable cell; ranks, never enlarges, the set.
    PreferredRoute,
    /// Ordered terminal alternatives for one selectable port-pool attachment.
    PreferredPort,
    /// Hard set of permitted one-based bottom-up rack start units.
    AllowedRackU,
    /// Ordered permitted rack start units; ranks, never enlarges, the set.
    PreferredRackU,
    /// The reference designator printed on a board for one part instance
    /// (RT-ARCH-799): a short identifier, unique among the parts of one board.
    ReferenceDesignator,
    /// `{x_mm y_mm rotation_deg side}` of a part on its board (RT-ARCH-812).
    Placement,
    /// `true` on a pin: the terminal is intentionally unconnected (RT-ARCH-812).
    NoConnect,
    /// Largest lowest-latency path between two terminals of a reachability domain, in whole
    /// picoseconds (RT-ARCH-818).
    MaxLatencyPs,
    /// Where a cell's own `+x` and `+y` axes point in its authoring block's frame: a placement
    /// frame that turns in three dimensions (RT-ARCH-820 stage a).
    OrientationAxes,
    /// Largest difference, over the minimum-hop paths between two terminals of a reachability
    /// domain, between the slowest and the fastest, in whole picoseconds; zero is allowed
    /// (RT-ARCH-818).
    MaxLatencyPathSpreadPs,
    /// Largest difference, over pairs of terminals whose fastest paths cross the same number of
    /// forwarding devices, between the largest and the smallest fastest-path latency, in whole
    /// picoseconds; zero is allowed (RT-ARCH-818).
    MaxLatencyPairSpreadPs,
    /// The tier of one switch instance, replacing the specification's `switch_tier` for that
    /// instance only (RT-ARCH-744): one of the specification vocabulary's tiers.
    SwitchTier,
}
impl ConstraintProperty {
    pub const ALL: [Self; 58] = [
        Self::RackU,
        Self::SiblingOrder,
        Self::PositionMm,
        Self::RotationDeg,
        Self::ConnectorPositionMm,
        Self::RoutePolicy,
        Self::RouteSegments,
        Self::Row,
        Self::PhysicalPort,
        Self::RequireRateBps,
        Self::MinRateBps,
        Self::BandwidthDownlinks,
        Self::BandwidthUplinks,
        Self::MaxOversubscription,
        Self::BandwidthDownlinkCells,
        Self::BandwidthUplinkCells,
        Self::RequireMode,
        Self::AllowedCableStock,
        Self::MaxLengthMm,
        Self::ReachabilityTerminals,
        Self::ProveCableFailures,
        Self::MaxHopCount,
        Self::PowerMembers,
        Self::MaxPowerMilliwatts,
        Self::RequiredRoute,
        Self::PlaneElements,
        Self::PlaneFromDomain,
        Self::ContractPlanes,
        Self::ContractDisjoint,
        Self::ContractAllowShared,
        Self::ContractSeverity,
        Self::ContractJudgeEndpointLocal,
        Self::ContractMinPlanes,
        Self::ContractMaxPlanesLost,
        Self::ContractEndpoints,
        Self::ContractFailureKinds,
        Self::WiringFrom,
        Self::WiringTo,
        Self::WiringPattern,
        Self::WiringMap,
        Self::WiringPairs,
        Self::WiringSeverity,
        Self::PreferredMode,
        Self::PreferredCableStock,
        Self::AllowedDevices,
        Self::PreferredDevice,
        Self::PreferredRoute,
        Self::PreferredPort,
        Self::AllowedRackU,
        Self::PreferredRackU,
        Self::ReferenceDesignator,
        Self::Placement,
        Self::NoConnect,
        Self::MaxLatencyPs,
        Self::OrientationAxes,
        Self::MaxLatencyPathSpreadPs,
        Self::MaxLatencyPairSpreadPs,
        Self::SwitchTier,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::RackU => "RT_RACK_U",
            Self::SiblingOrder => "RT_SIBLING_ORDER",
            Self::PositionMm => "RT_POSITION_MM",
            Self::RotationDeg => "RT_ROTATION_DEG",
            Self::ConnectorPositionMm => "RT_CONNECTOR_POSITION_MM",
            Self::RoutePolicy => "RT_ROUTE_POLICY",
            Self::RouteSegments => "RT_ROUTE_SEGMENTS",
            Self::Row => "RT_ROW",
            Self::PhysicalPort => "RT_PHYSICAL_PORT",
            Self::RequireRateBps => "RT_REQUIRE_RATE_BPS",
            Self::MinRateBps => "RT_MIN_RATE_BPS",
            Self::BandwidthDownlinks => "RT_BANDWIDTH_DOWNLINKS",
            Self::BandwidthUplinks => "RT_BANDWIDTH_UPLINKS",
            Self::MaxOversubscription => "RT_MAX_OVERSUBSCRIPTION",
            Self::BandwidthDownlinkCells => "RT_BANDWIDTH_DOWNLINK_CELLS",
            Self::BandwidthUplinkCells => "RT_BANDWIDTH_UPLINK_CELLS",
            Self::RequireMode => "RT_REQUIRE_MODE",
            Self::AllowedCableStock => "RT_ALLOWED_CABLE_STOCK",
            Self::MaxLengthMm => "RT_MAX_LENGTH_MM",
            Self::ReachabilityTerminals => "RT_REACHABILITY_TERMINALS",
            Self::ProveCableFailures => "RT_PROVE_CABLE_FAILURES",
            Self::MaxHopCount => "RT_MAX_HOP_COUNT",
            Self::PowerMembers => "RT_POWER_MEMBERS",
            Self::MaxPowerMilliwatts => "RT_MAX_POWER_MILLIWATTS",
            Self::RequiredRoute => "RT_REQUIRED_ROUTE",
            Self::PlaneElements => "RT_PLANE_ELEMENTS",
            Self::PlaneFromDomain => "RT_PLANE_FROM_DOMAIN",
            Self::ContractPlanes => "RT_CONTRACT_PLANES",
            Self::ContractDisjoint => "RT_CONTRACT_DISJOINT",
            Self::ContractAllowShared => "RT_CONTRACT_ALLOW_SHARED",
            Self::ContractSeverity => "RT_CONTRACT_SEVERITY",
            Self::ContractJudgeEndpointLocal => "RT_CONTRACT_JUDGE_ENDPOINT_LOCAL",
            Self::ContractMinPlanes => "RT_CONTRACT_MIN_PLANES",
            Self::ContractMaxPlanesLost => "RT_CONTRACT_MAX_PLANES_LOST",
            Self::ContractEndpoints => "RT_CONTRACT_ENDPOINTS",
            Self::ContractFailureKinds => "RT_CONTRACT_FAILURE_KINDS",
            Self::WiringFrom => "RT_WIRING_FROM",
            Self::WiringTo => "RT_WIRING_TO",
            Self::WiringPattern => "RT_WIRING_PATTERN",
            Self::WiringMap => "RT_WIRING_MAP",
            Self::WiringPairs => "RT_WIRING_PAIRS",
            Self::WiringSeverity => "RT_WIRING_SEVERITY",
            Self::PreferredMode => "RT_PREFERRED_MODE",
            Self::PreferredCableStock => "RT_PREFERRED_CABLE_STOCK",
            Self::AllowedDevices => "RT_ALLOWED_DEVICES",
            Self::PreferredDevice => "RT_PREFERRED_DEVICE",
            Self::PreferredRoute => "RT_PREFERRED_ROUTE",
            Self::PreferredPort => "RT_PREFERRED_PORT",
            Self::AllowedRackU => "RT_ALLOWED_RACK_U",
            Self::PreferredRackU => "RT_PREFERRED_RACK_U",
            Self::ReferenceDesignator => "RT_REFERENCE_DESIGNATOR",
            Self::Placement => "RT_PLACEMENT",
            Self::NoConnect => "RT_NO_CONNECT",
            Self::MaxLatencyPs => "RT_MAX_LATENCY_PS",
            Self::OrientationAxes => "RT_ORIENTATION_AXES",
            Self::MaxLatencyPathSpreadPs => "RT_MAX_LATENCY_PATH_SPREAD_PS",
            Self::MaxLatencyPairSpreadPs => "RT_MAX_LATENCY_PAIR_SPREAD_PS",
            Self::SwitchTier => "RT_SWITCH_TIER",
        }
    }
    pub fn parse(s: &str) -> anyhow::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name() == s)
            .ok_or_else(|| anyhow::anyhow!("unsupported property {s}"))
    }
}
/// An actual producer-reported source occurrence; absent location is not line one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstraintOrigin {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}
impl std::fmt::Display for ConstraintOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.file)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "EncodedObligation", into = "EncodedObligation")]
pub struct ConstraintObligation {
    pub target: String,
    pub kind: ObjectKind,
    pub property: ConstraintProperty,
    pub value: ConstraintValue,
    pub origins: Vec<ConstraintOrigin>,
    pub is_default: bool,
    /// The authoring placement of a clause written inside `current_block` (RT-ARCH-814 step 4b.3):
    /// the canonical path of the block the target and value paths are relative to, which is also
    /// the origin of a relative `RT_POSITION_MM`. `None` is a root clause with absolute paths.
    pub scope: Option<String>,
}
const OBLIGATION_DOMAIN: &str = "computwin.constraint-obligation.v1";

fn obligation_identity(domain: &str, obligation: &ConstraintObligation) -> String {
    use sha2::{Digest, Sha256};
    // A root clause hashes exactly as before; a scoped one also binds its scope, so two clauses
    // that differ only in where they were authored are two obligations.
    let bytes = match &obligation.scope {
        None => serde_json::to_vec(&(
            domain,
            obligation.kind,
            &obligation.target,
            obligation.property.name(),
            &obligation.value,
            obligation.is_default,
        )),
        Some(scope) => serde_json::to_vec(&(
            domain,
            obligation.kind,
            &obligation.target,
            obligation.property.name(),
            &obligation.value,
            obligation.is_default,
            scope,
        )),
    }
    .expect("typed clause");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

impl ConstraintObligation {
    /// Semantic identity excludes source ordering and location. Occurrences are separate.
    pub fn id(&self) -> String {
        obligation_identity(OBLIGATION_DOMAIN, self)
    }
    pub fn source_description(&self) -> String {
        self.origins
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedObligation {
    id: String,
    target: String,
    kind: ObjectKind,
    property: ConstraintProperty,
    value: ConstraintValue,
    origins: Vec<ConstraintOrigin>,
    is_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}
impl From<ConstraintObligation> for EncodedObligation {
    fn from(value: ConstraintObligation) -> Self {
        Self {
            id: value.id(),
            target: value.target,
            kind: value.kind,
            property: value.property,
            value: value.value,
            origins: value.origins,
            is_default: value.is_default,
            scope: value.scope,
        }
    }
}
impl TryFrom<EncodedObligation> for ConstraintObligation {
    type Error = String;
    fn try_from(value: EncodedObligation) -> Result<Self, String> {
        let result = Self {
            target: value.target,
            kind: value.kind,
            property: value.property,
            value: value.value,
            origins: value.origins,
            is_default: value.is_default,
            scope: value.scope,
        };
        if value.id != result.id() {
            return Err("constraint obligation identity mismatch".into());
        }
        if result
            .origins
            .iter()
            .any(|o| o.file.is_empty() || o.line == Some(0))
        {
            return Err("invalid constraint source occurrence".into());
        }
        if result.is_default && !result.origins.is_empty() {
            return Err("library default cannot claim an authored source occurrence".into());
        }
        if !result.is_default && result.origins.is_empty() {
            return Err("authored obligation requires source occurrences".into());
        }
        Ok(result)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintSet {
    pub profile: String,
    pub tcl_version: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_documents: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub domains: BTreeMap<String, crate::constraint_domains::NetworkDomain>,
    /// Authored planes by name (RT-ARCH-742).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub planes: BTreeMap<String, ConstraintDeclaration>,
    /// Authored plane contracts by name (RT-ARCH-742).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub contracts: BTreeMap<String, ConstraintDeclaration>,
    /// Authored wiring rules by name (RT-ARCH-812).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wiring_rules: BTreeMap<String, ConstraintDeclaration>,
    pub obligations: Vec<ConstraintObligation>,
}
/// One authored plane or contract declaration with its source occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstraintDeclaration {
    pub name: String,
    pub origins: Vec<ConstraintOrigin>,
}
impl ConstraintSet {
    /// Validate retained source identity without opening any original producer files.
    pub fn validate_source_origins(&self) -> anyhow::Result<()> {
        self.validate_source_origins_with(&std::collections::BTreeSet::new())
    }

    /// [`Self::validate_source_origins`] where the network domains named in `terminals_elsewhere`
    /// have their `RT_REACHABILITY_TERMINALS` clause outside this set (a clause that names a set of
    /// pins is kept with the scoped clauses of the evaluation, never in the root obligations).
    pub fn validate_source_origins_with(
        &self,
        terminals_elsewhere: &std::collections::BTreeSet<String>,
    ) -> anyhow::Result<()> {
        for (path, hash) in &self.source_documents {
            anyhow::ensure!(
                !path.is_empty()
                    && hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "invalid constraint source document"
            );
        }
        for (name, domain) in &self.domains {
            domain.validate()?;
            anyhow::ensure!(name == &domain.name, "network domain key/name mismatch");
            for origin in &domain.origins {
                anyhow::ensure!(
                    self.source_documents.contains_key(&origin.file),
                    "network domain declaration lacks captured source identity"
                );
            }
            if !terminals_elsewhere.contains(name)
                && !self.obligations.iter().any(|o| {
                    o.kind == ObjectKind::Domain
                        && &o.target == name
                        && o.property == ConstraintProperty::ReachabilityTerminals
                })
            {
                use crate::constraint_diagnostics::*;
                let mut failure = ConstraintFailure::message(
                    ConstraintFailureClass::InvalidConstraint,
                    format!("unused network domain {name}: requires RT_REACHABILITY_TERMINALS"),
                )
                .with_obligations(
                    self.obligations.iter().filter(|clause| {
                        clause.kind == ObjectKind::Domain && &clause.target == name
                    }),
                    self,
                );
                if failure.diagnostics[0].declarations.is_empty() {
                    failure.diagnostics[0]
                        .declarations
                        .push(domain_reference(domain, &self.source_documents));
                }
                return Err(failure.into());
            }
        }
        for (kind, declared) in [
            ("plane", &self.planes),
            ("contract", &self.contracts),
            ("wiring rule", &self.wiring_rules),
        ] {
            for (name, declaration) in declared {
                anyhow::ensure!(
                    !name.trim().is_empty() && name == &declaration.name,
                    "{kind} key/name mismatch"
                );
                anyhow::ensure!(
                    !declaration.origins.is_empty()
                        && declaration.origins.iter().all(|origin| {
                            origin.line != Some(0)
                                && self.source_documents.contains_key(&origin.file)
                        }),
                    "{kind} {name} lacks a captured declaration origin"
                );
            }
        }
        for obligation in &self.obligations {
            if obligation.kind == ObjectKind::Domain {
                anyhow::ensure!(
                    self.domains.contains_key(&obligation.target),
                    "undeclared network domain {}",
                    obligation.target
                );
            }
            if obligation.kind == ObjectKind::Plane {
                anyhow::ensure!(
                    self.planes.contains_key(&obligation.target),
                    "undeclared plane {}",
                    obligation.target
                );
            }
            if obligation.kind == ObjectKind::Contract {
                anyhow::ensure!(
                    self.contracts.contains_key(&obligation.target),
                    "undeclared contract {}",
                    obligation.target
                );
            }
            if obligation.kind == ObjectKind::WiringRule {
                anyhow::ensure!(
                    self.wiring_rules.contains_key(&obligation.target),
                    "undeclared wiring rule {}",
                    obligation.target
                );
            }
            for origin in &obligation.origins {
                anyhow::ensure!(
                    self.source_documents.contains_key(&origin.file) && origin.line != Some(0),
                    "constraint source occurrence has no captured document identity"
                );
            }
        }
        Ok(())
    }
}
/// Fixed property shape shared by frontend encoding and offline consumers.
pub fn metadata(property: ConstraintProperty) -> (&'static str, &'static str, bool) {
    use ConstraintProperty::*;
    match property {
        RackU => ("cell", "unsigned", true),
        SiblingOrder => ("cell", "nonnegative", true),
        PositionMm => ("cell", "position", true),
        RotationDeg => ("cell", "angle_udeg", true),
        ConnectorPositionMm => ("pin", "position_nm", true),
        RoutePolicy => ("cell", "text", true),
        RouteSegments => ("cell", "alternatives", true),
        Row => ("cell", "cells", true),
        AllowedDevices | PreferredDevice => ("cell", "alternatives", false),
        BandwidthDownlinks | BandwidthUplinks => ("cell", "pins", true),
        BandwidthDownlinkCells | BandwidthUplinkCells => ("cell", "cells", true),
        MaxOversubscription => ("cell", "ratio", true),
        ReachabilityTerminals => ("cell domain", "pins", true),
        ProveCableFailures => ("domain", "unsigned", true),
        MaxHopCount => ("cell domain", "unsigned", true),
        PowerMembers => ("cell", "cells", true),
        MaxPowerMilliwatts => ("cell", "nonnegative", true),
        PhysicalPort => ("pin port", "text", true),
        PreferredPort => ("pin", "alternatives", false),
        AllowedRackU | PreferredRackU => ("cell", "alternatives", false),
        ReferenceDesignator | SwitchTier => ("cell", "text", true),
        Placement => ("cell", "placement", true),
        NoConnect => ("pin", "text", false),
        MaxLatencyPs => ("cell domain", "unsigned", true),
        OrientationAxes => ("cell", "orientation", true),
        // A spread of zero is a legitimate bound: all such paths are equal.
        MaxLatencyPathSpreadPs | MaxLatencyPairSpreadPs => ("cell domain", "nonnegative", true),
        RequireRateBps | MinRateBps | MaxLengthMm => ("net", "unsigned", false),
        RequireMode => ("net", "text", false),
        // Elements are typed `kind:path` references to cells, assemblies, lanes and crossbars.
        PlaneElements => ("plane", "elements", true),
        PlaneFromDomain => ("plane", "domain", true),
        ContractPlanes => ("contract", "planes", true),
        ContractDisjoint => ("contract", "alternatives", true),
        ContractAllowShared => ("contract", "elements", true),
        ContractSeverity | ContractJudgeEndpointLocal => ("contract", "text", true),
        ContractMinPlanes | ContractMaxPlanesLost => ("contract", "unsigned", true),
        ContractEndpoints => ("contract", "elements", true),
        ContractFailureKinds => ("contract", "alternatives", true),
        WiringFrom | WiringTo => ("wiring_rule", "pins", true),
        WiringPattern | WiringMap | WiringSeverity => ("wiring_rule", "text", true),
        WiringPairs => ("wiring_rule", "pin_pairs", true),
        RequiredRoute | PreferredRoute => ("cell", "alternatives", true),
        PreferredMode => ("net", "alternatives", false),
        // A net constrains its authored cables; a cell must be a link_request
        // (RT-ARCH-122), whose stock is chosen from this allowed set.
        AllowedCableStock | PreferredCableStock => ("net cell", "alternatives", false),
    }
}
/// Unit and enforcement boundary for a registered RackTwin property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyDescriptor {
    pub name: &'static str,
    pub value_type: &'static str,
    pub unit: Option<&'static str>,
    pub kinds: &'static [ObjectKind],
    pub singleton: bool,
    pub phase: &'static str,
    pub validator: &'static str,
}
impl ConstraintProperty {
    /// Registry metadata does not enable the property. A native engine must
    /// explicitly enable only the properties whose validators it implements.
    pub fn descriptor(self) -> PropertyDescriptor {
        use ConstraintProperty::*;
        let (_, value_type, singleton) = metadata(self);
        let (unit, kinds, phase, validator): (_, &[_], _, _) = match self {
            RackU => (
                Some("rack_u"),
                &[ObjectKind::Cell],
                "physical",
                "rack_placement",
            ),
            PositionMm => (
                Some("mm"),
                &[ObjectKind::Cell],
                "physical",
                "rack_coordinates",
            ),
            RotationDeg => (
                Some("deg"),
                &[ObjectKind::Cell],
                "physical",
                "frame_rotation",
            ),
            ConnectorPositionMm => (
                Some("mm"),
                &[ObjectKind::Pin],
                "physical",
                "authored_connector_coordinates",
            ),
            RoutePolicy | RouteSegments => (
                None,
                &[ObjectKind::Cell],
                "physical",
                "fixed_physical_route",
            ),
            SiblingOrder => (None, &[ObjectKind::Cell], "resolution", "hierarchy_order"),
            Row => (None, &[ObjectKind::Cell], "physical", "rack_row_membership"),
            PhysicalPort => (
                None,
                &[ObjectKind::Pin, ObjectKind::Port],
                "binding",
                "physical_port_binding",
            ),
            RequireRateBps | MinRateBps => {
                (Some("bit/s"), &[ObjectKind::Net], "physical", "link_rate")
            }
            BandwidthDownlinks
            | BandwidthUplinks
            | BandwidthDownlinkCells
            | BandwidthUplinkCells
            | MaxOversubscription => (
                None,
                &[ObjectKind::Cell],
                "resolution",
                "aggregate_configured_bandwidth",
            ),
            RequireMode => (None, &[ObjectKind::Net], "physical", "link_mode"),
            AllowedCableStock => (
                None,
                &[ObjectKind::Net, ObjectKind::Cell],
                "resolution",
                "cable_stock_membership",
            ),
            MaxLengthMm => (Some("mm"), &[ObjectKind::Net], "physical", "cable_reach"),
            ReachabilityTerminals => (
                None,
                &[ObjectKind::Cell, ObjectKind::Domain],
                "physical",
                "hop_domain_membership",
            ),
            ProveCableFailures => (
                Some("cables"),
                &[ObjectKind::Domain],
                "physical",
                "survivable_reachability",
            ),
            MaxHopCount => (
                Some("graph_edges"),
                &[ObjectKind::Cell, ObjectKind::Domain],
                "physical",
                "exact_terminal_path_bound",
            ),
            PowerMembers => (
                None,
                &[ObjectKind::Cell],
                "physical",
                "power_budget_membership",
            ),
            MaxPowerMilliwatts => (Some("mW"), &[ObjectKind::Cell], "physical", "power_budget"),
            RequiredRoute => (None, &[ObjectKind::Cell], "resolution", "route_membership"),
            PlaneElements | PlaneFromDomain => {
                (None, &[ObjectKind::Plane], "physical", "plane_membership")
            }
            ContractPlanes
            | ContractDisjoint
            | ContractAllowShared
            | ContractSeverity
            | ContractJudgeEndpointLocal
            | ContractMinPlanes
            | ContractMaxPlanesLost
            | ContractEndpoints
            | ContractFailureKinds => (None, &[ObjectKind::Contract], "physical", "plane_contract"),
            WiringFrom | WiringTo | WiringPattern | WiringMap | WiringPairs | WiringSeverity => {
                (None, &[ObjectKind::WiringRule], "physical", "wiring_rule")
            }
            PreferredMode => (
                None,
                &[ObjectKind::Net],
                "resolution",
                "mode_preference_ranking",
            ),
            AllowedDevices => (
                None,
                &[ObjectKind::Cell],
                "resolution",
                "device_specification_membership",
            ),
            PreferredDevice => (
                None,
                &[ObjectKind::Cell],
                "resolution",
                "device_preference_ranking",
            ),
            PreferredCableStock => (
                None,
                &[ObjectKind::Net, ObjectKind::Cell],
                "resolution",
                "stock_preference_ranking",
            ),
            PreferredRoute => (
                None,
                &[ObjectKind::Cell],
                "resolution",
                "route_preference_ranking",
            ),
            PreferredPort => (
                None,
                &[ObjectKind::Pin],
                "resolution",
                "port_preference_ranking",
            ),
            AllowedRackU => (
                Some("rack_u"),
                &[ObjectKind::Cell],
                "resolution",
                "rack_placement_membership",
            ),
            PreferredRackU => (
                Some("rack_u"),
                &[ObjectKind::Cell],
                "resolution",
                "rack_placement_preference_ranking",
            ),
            ReferenceDesignator => (
                None,
                &[ObjectKind::Cell],
                "physical",
                "reference_designator_uniqueness",
            ),
            SwitchTier => (None, &[ObjectKind::Cell], "resolution", "switch_tier"),
            Placement => (
                Some("mm"),
                &[ObjectKind::Cell],
                "physical",
                "board_placement",
            ),
            NoConnect => (None, &[ObjectKind::Pin], "physical", "declared_no_connect"),
            MaxLatencyPs => (
                Some("ps"),
                &[ObjectKind::Cell, ObjectKind::Domain],
                "physical",
                "exact_terminal_latency_bound",
            ),
            OrientationAxes => (None, &[ObjectKind::Cell], "physical", "frame_orientation"),
            MaxLatencyPathSpreadPs => (
                Some("ps"),
                &[ObjectKind::Cell, ObjectKind::Domain],
                "physical",
                "minimum_hop_path_latency_spread_bound",
            ),
            MaxLatencyPairSpreadPs => (
                Some("ps"),
                &[ObjectKind::Cell, ObjectKind::Domain],
                "physical",
                "equal_hop_pair_latency_spread_bound",
            ),
        };
        PropertyDescriptor {
            name: self.name(),
            value_type,
            unit,
            kinds,
            singleton,
            phase,
            validator,
        }
    }
}

/// Selected producer output claim; independent refinement must check its exact mode tuple.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConfiguredCable {
    pub mode: String,
    pub rate_bps: Option<u64>,
    /// Exact cable length in whole nanometers (RT-ARCH-797).
    pub length_nm: Option<u64>,
}

#[cfg(test)]
mod obligation_identity_tests {
    use super::{
        obligation_identity, ConstraintObligation, ConstraintProperty, ConstraintValue,
        EncodedObligation, ObjectKind, OBLIGATION_DOMAIN,
    };

    fn sample() -> ConstraintObligation {
        ConstraintObligation {
            target: "obligation-cell".into(),
            kind: ObjectKind::Cell,
            property: ConstraintProperty::RackU,
            value: ConstraintValue::Unsigned(1),
            origins: Vec::new(),
            is_default: true,
            scope: None,
        }
    }

    #[test]
    fn the_obligation_identity_is_the_v1_domain_and_any_other_is_rejected() {
        assert_eq!(OBLIGATION_DOMAIN, "computwin.constraint-obligation.v1");
        let obligation = sample();
        let current = obligation.id();
        assert!(current.starts_with("sha256:"));
        assert_eq!(obligation_identity(OBLIGATION_DOMAIN, &obligation), current);
        let decoded = ConstraintObligation::try_from(EncodedObligation::from(obligation.clone()))
            .expect("v1 obligation identity");
        assert_eq!(decoded, obligation);

        for domain in [
            "racktwin.constraint-obligation.v1",
            "computwin.constraint-obligation.v2",
            "computwin.constraint-obligation.v0",
            "",
        ] {
            let mut encoded = EncodedObligation::from(obligation.clone());
            encoded.id = obligation_identity(domain, &obligation);
            assert!(
                ConstraintObligation::try_from(encoded).is_err(),
                "{domain} must be rejected"
            );
        }
    }
}
