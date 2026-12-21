//! Typed, namespaced rack identities (RT-ARCH-087).
//!
//! Intent resolution historically used conventionally spelled keys such as
//! `compute_rack`, `<tier>_rack` and `compute_rack_partial_<n>` as both map
//! keys and semantic identity. A fabric tier named `compute` therefore derived
//! the same key as the generated endpoint rack and could overwrite it.
//!
//! This module owns the closed identity type and its external encodings. It
//! never mints an identity: intent resolution allocates generated identities
//! through `fabric_model::rack_identity::RackIdentityRegistry`, and the DSL
//! only names authored symbolic IDs.
//!
//! - [`RackIdentity`] is a closed, typed identity: authored symbolic racks are
//!   distinct from generated racks, generated racks carry their role
//!   (endpoint, tier switch, integrated endpoint/router, family-specific),
//!   tier ordinal, topology family, exact population variant and scope, and a
//!   derived rack names its typed source and exact population variant.
//! - [`RackIdentity::compatibility_key`] is the presentation/compatibility
//!   spelling used by existing structure templates, elevations and
//!   `RackDef.template`. It is not injective across identities and must never
//!   be decoded back into semantic ownership.
//! - [`RackIdentity::encode_v1`] / [`RackIdentity::decode_v1`] form the
//!   versioned, injective external encoding. Decoding accepts only canonical
//!   spellings, so encode and decode are mutually inverse.

use std::fmt;

/// Topology family that owns a generated family-specific or integrated rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RackTopologyFamily {
    Clos,
    InfiniBand,
    Dragonfly,
    Torus,
    Hypercube,
}

impl RackTopologyFamily {
    fn token(self) -> &'static str {
        match self {
            Self::Clos => "clos",
            Self::InfiniBand => "infiniband",
            Self::Dragonfly => "dragonfly",
            Self::Torus => "torus",
            Self::Hypercube => "hypercube",
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        Some(match token {
            "clos" => Self::Clos,
            "infiniband" => Self::InfiniBand,
            "dragonfly" => Self::Dragonfly,
            "torus" => Self::Torus,
            "hypercube" => Self::Hypercube,
            _ => return None,
        })
    }
}

impl From<&crate::family::FabricFamily> for RackTopologyFamily {
    fn from(family: &crate::family::FabricFamily) -> Self {
        match family {
            crate::family::FabricFamily::Clos => Self::Clos,
            crate::family::FabricFamily::InfiniBand => Self::InfiniBand,
            crate::family::FabricFamily::Dragonfly => Self::Dragonfly,
            crate::family::FabricFamily::Torus => Self::Torus,
            crate::family::FabricFamily::Hypercube => Self::Hypercube,
        }
    }
}

/// Family-specific generated rack roles that are not a per-tier switch rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FamilyRackRole {
    DragonflyGroupSwitch,
    HypercubeSwitch,
    TorusRouter,
    TorusSwitch,
}

impl FamilyRackRole {
    fn token(self) -> &'static str {
        match self {
            Self::DragonflyGroupSwitch => "dragonfly-group-switch",
            Self::HypercubeSwitch => "hypercube-switch",
            Self::TorusRouter => "torus-router",
            Self::TorusSwitch => "torus-switch",
        }
    }

    fn from_token(token: &str) -> Option<Self> {
        Some(match token {
            "dragonfly-group-switch" => Self::DragonflyGroupSwitch,
            "hypercube-switch" => Self::HypercubeSwitch,
            "torus-router" => Self::TorusRouter,
            "torus-switch" => Self::TorusSwitch,
            _ => return None,
        })
    }

    fn compatibility_stem(self) -> &'static str {
        match self {
            Self::DragonflyGroupSwitch => "group_switch_rack",
            Self::HypercubeSwitch => "hypercube_switch_rack",
            Self::TorusRouter => "torus_router_rack",
            Self::TorusSwitch => "torus_switch_rack",
        }
    }
}

/// Exact population variant of a generated or derived rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RackVariant {
    /// The full authored or generated population.
    Full,
    /// A partial rack holding `members` topology members (nodes or switches).
    Partial { members: u32 },
    /// A full-topology rack holding only `endpoints` endpoint members.
    EndpointPartial { endpoints: u32 },
    /// A partial rack with `members` topology members and `endpoints` endpoints.
    PartialWithEndpoints { members: u32, endpoints: u32 },
}

impl RackVariant {
    fn encode(self, fields: &mut Vec<String>) {
        match self {
            Self::Full => fields.push("full".into()),
            Self::Partial { members } => {
                fields.push("partial".into());
                fields.push(members.to_string());
            }
            Self::EndpointPartial { endpoints } => {
                fields.push("endpoint-partial".into());
                fields.push(endpoints.to_string());
            }
            Self::PartialWithEndpoints { members, endpoints } => {
                fields.push("partial-endpoints".into());
                fields.push(members.to_string());
                fields.push(endpoints.to_string());
            }
        }
    }

    fn describe(self) -> String {
        match self {
            Self::Full => String::new(),
            Self::Partial { members } => format!(" (partial, {members} members)"),
            Self::EndpointPartial { endpoints } => {
                format!(" (endpoint-partial, {endpoints} endpoints)")
            }
            Self::PartialWithEndpoints { members, endpoints } => {
                format!(" (partial, {members} members, {endpoints} endpoints)")
            }
        }
    }
}

/// Ownership scope of a generated rack.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RackScope {
    /// Fabric-global generated rack.
    Fabric,
    /// A rack generated within one named authored scope.
    Scoped(String),
}

/// Role of a generated rack.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GeneratedRackRole {
    /// Separate endpoint (compute) rack.
    Endpoint,
    /// Per-tier switch rack. Ownership is the tier ordinal; the name is the
    /// authored display/compatibility label.
    TierSwitch { tier_index: u32, tier_name: String },
    /// One physical rack that explicitly owns both the endpoints and the
    /// tier's routers (Torus/Hypercube blade mode). This is a typed shared
    /// owner, not an exception to a string-collision rule.
    IntegratedEndpointRouter {
        family: RackTopologyFamily,
        tier_index: u32,
        tier_name: String,
    },
    /// Family-specific generated rack.
    Family {
        family: RackTopologyFamily,
        role: FamilyRackRole,
    },
}

/// Closed typed rack identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RackIdentity {
    /// An authored symbolic rack/elevation ID. Never minted by resolution.
    Authored { id: String },
    /// A rack minted by intent resolution.
    Generated {
        role: GeneratedRackRole,
        variant: RackVariant,
        scope: RackScope,
    },
    /// An exact population variant derived from one typed source rack
    /// (for example an authored endpoint elevation reduced to the final
    /// partial rack's compute population). The source keeps its own
    /// identity; the derivation never aliases it.
    Derived {
        source: Box<RackIdentity>,
        variant: RackVariant,
    },
}

const ENCODING_PREFIX: &str = "computwin.rack-id/v1";

impl RackIdentity {
    /// Generated fabric-scope identity.
    pub fn generated(role: GeneratedRackRole, variant: RackVariant) -> Self {
        Self::Generated {
            role,
            variant,
            scope: RackScope::Fabric,
        }
    }

    /// Authored symbolic identity.
    pub fn authored(id: impl Into<String>) -> Self {
        Self::Authored { id: id.into() }
    }

    /// Exact population variant derived from `source`.
    pub fn derived(source: RackIdentity, variant: RackVariant) -> Self {
        Self::Derived {
            source: Box::new(source),
            variant,
        }
    }

    /// The identity with its population variant reset to [`RackVariant::Full`]:
    /// the owner whose elevation binding every partial variant shares.
    pub fn base(&self) -> RackIdentity {
        match self {
            Self::Authored { .. } => self.clone(),
            Self::Generated { role, scope, .. } => Self::Generated {
                role: role.clone(),
                variant: RackVariant::Full,
                scope: scope.clone(),
            },
            Self::Derived { source, .. } => source.base(),
        }
    }

    /// Population variant of a generated or derived identity.
    pub fn variant(&self) -> Option<RackVariant> {
        match self {
            Self::Authored { .. } => None,
            Self::Generated { variant, .. } | Self::Derived { variant, .. } => Some(*variant),
        }
    }

    /// Compatibility spelling used by existing structure template and
    /// elevation maps. Distinct identities may share it; it is presentation,
    /// never semantic authority, and is deliberately not decodable.
    pub fn compatibility_key(&self) -> String {
        match self {
            Self::Authored { id } => id.clone(),
            Self::Generated { role, variant, .. } => {
                let stem = match role {
                    GeneratedRackRole::Endpoint
                    | GeneratedRackRole::IntegratedEndpointRouter { .. } => {
                        "compute_rack".to_string()
                    }
                    GeneratedRackRole::TierSwitch { tier_name, .. } => format!("{tier_name}_rack"),
                    GeneratedRackRole::Family { role, .. } => role.compatibility_stem().to_string(),
                };
                match variant {
                    RackVariant::Full => stem,
                    RackVariant::Partial { members } => format!("{stem}_partial_{members}"),
                    RackVariant::EndpointPartial { endpoints } => {
                        format!("{stem}_endpoint_partial_{endpoints}")
                    }
                    RackVariant::PartialWithEndpoints { members, endpoints } => {
                        format!("{stem}_partial_{members}_endpoints_{endpoints}")
                    }
                }
            }
            Self::Derived { source, variant } => {
                let source = source.compatibility_key();
                match variant {
                    RackVariant::Full => format!("{source}__full"),
                    // Existing spelling of a compute-population reduction.
                    RackVariant::EndpointPartial { endpoints } => {
                        format!("{source}__partial_{endpoints}")
                    }
                    RackVariant::Partial { members } => format!("{source}__members_{members}"),
                    RackVariant::PartialWithEndpoints { members, endpoints } => {
                        format!("{source}__members_{members}_endpoints_{endpoints}")
                    }
                }
            }
        }
    }

    /// Human-readable owner description for diagnostics.
    pub fn describe(&self) -> String {
        match self {
            Self::Authored { id } => format!("authored rack '{id}'"),
            Self::Generated {
                role,
                variant,
                scope,
            } => {
                let role = match role {
                    GeneratedRackRole::Endpoint => "generated endpoint rack".to_string(),
                    GeneratedRackRole::TierSwitch {
                        tier_index,
                        tier_name,
                    } => format!(
                        "generated switch rack of fabric.tiers[{tier_index}] '{tier_name}'"
                    ),
                    GeneratedRackRole::IntegratedEndpointRouter {
                        family,
                        tier_index,
                        tier_name,
                    } => format!(
                        "generated integrated {} endpoint/router rack of fabric.tiers[{tier_index}] '{tier_name}'",
                        family.token()
                    ),
                    GeneratedRackRole::Family { family, role } => {
                        format!("generated {} {} rack", family.token(), role.token())
                    }
                };
                let scope = match scope {
                    RackScope::Fabric => String::new(),
                    RackScope::Scoped(scope) => format!(" in scope '{scope}'"),
                };
                format!("{role}{}{scope}", variant.describe())
            }
            Self::Derived { source, variant } => {
                format!("derived{} of {}", variant.describe(), source.describe())
            }
        }
    }

    /// Versioned, injective external encoding.
    pub fn encode_v1(&self) -> String {
        let mut fields: Vec<String> = vec![ENCODING_PREFIX.to_string()];
        self.encode_fields(&mut fields);
        fields.join("/")
    }

    fn encode_fields(&self, fields: &mut Vec<String>) {
        match self {
            Self::Authored { id } => {
                fields.push("authored".into());
                fields.push(escape(id));
            }
            Self::Generated {
                role,
                variant,
                scope,
            } => {
                fields.push("generated".into());
                match role {
                    GeneratedRackRole::Endpoint => fields.push("endpoint".into()),
                    GeneratedRackRole::TierSwitch {
                        tier_index,
                        tier_name,
                    } => {
                        fields.push("tier-switch".into());
                        fields.push(tier_index.to_string());
                        fields.push(escape(tier_name));
                    }
                    GeneratedRackRole::IntegratedEndpointRouter {
                        family,
                        tier_index,
                        tier_name,
                    } => {
                        fields.push("integrated-endpoint-router".into());
                        fields.push(family.token().into());
                        fields.push(tier_index.to_string());
                        fields.push(escape(tier_name));
                    }
                    GeneratedRackRole::Family { family, role } => {
                        fields.push("family".into());
                        fields.push(family.token().into());
                        fields.push(role.token().into());
                    }
                }
                variant.encode(fields);
                match scope {
                    RackScope::Fabric => fields.push("fabric".into()),
                    RackScope::Scoped(scope) => {
                        fields.push("scoped".into());
                        fields.push(escape(scope));
                    }
                }
            }
            Self::Derived { source, variant } => {
                // Prefix form: the variant is fixed-arity, so the nested
                // source encoding is unambiguous.
                fields.push("derived".into());
                variant.encode(fields);
                source.encode_fields(fields);
            }
        }
    }

    /// Decode [`RackIdentity::encode_v1`]. Non-canonical spellings are
    /// rejected, so decode and encode are mutually inverse.
    pub fn decode_v1(encoded: &str) -> Result<Self, RackIdentityError> {
        let malformed = || RackIdentityError::MalformedEncoding(encoded.to_string());
        let rest = encoded
            .strip_prefix(ENCODING_PREFIX)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(malformed)?;
        let mut fields = rest.split('/');
        let identity = decode_fields(&mut fields, 0).ok_or_else(malformed)?;
        if fields.next().is_some() || identity.encode_v1() != encoded {
            return Err(malformed());
        }
        Ok(identity)
    }
}

/// Bound on nested derivations accepted by the decoder.
const MAX_DERIVATION_DEPTH: usize = 8;

fn decode_number(field: &str) -> Option<u32> {
    let value: u32 = field.parse().ok()?;
    (value.to_string() == field).then_some(value)
}

fn decode_variant<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Option<RackVariant> {
    Some(match fields.next()? {
        "full" => RackVariant::Full,
        "partial" => RackVariant::Partial {
            members: decode_number(fields.next()?)?,
        },
        "endpoint-partial" => RackVariant::EndpointPartial {
            endpoints: decode_number(fields.next()?)?,
        },
        "partial-endpoints" => RackVariant::PartialWithEndpoints {
            members: decode_number(fields.next()?)?,
            endpoints: decode_number(fields.next()?)?,
        },
        _ => return None,
    })
}

fn decode_fields<'a>(
    fields: &mut impl Iterator<Item = &'a str>,
    depth: usize,
) -> Option<RackIdentity> {
    Some(match fields.next()? {
        "authored" => RackIdentity::Authored {
            id: unescape(fields.next()?)?,
        },
        "generated" => {
            let role = match fields.next()? {
                "endpoint" => GeneratedRackRole::Endpoint,
                "tier-switch" => GeneratedRackRole::TierSwitch {
                    tier_index: decode_number(fields.next()?)?,
                    tier_name: unescape(fields.next()?)?,
                },
                "integrated-endpoint-router" => GeneratedRackRole::IntegratedEndpointRouter {
                    family: RackTopologyFamily::from_token(fields.next()?)?,
                    tier_index: decode_number(fields.next()?)?,
                    tier_name: unescape(fields.next()?)?,
                },
                "family" => GeneratedRackRole::Family {
                    family: RackTopologyFamily::from_token(fields.next()?)?,
                    role: FamilyRackRole::from_token(fields.next()?)?,
                },
                _ => return None,
            };
            let variant = decode_variant(fields)?;
            let scope = match fields.next()? {
                "fabric" => RackScope::Fabric,
                "scoped" => RackScope::Scoped(unescape(fields.next()?)?),
                _ => return None,
            };
            RackIdentity::Generated {
                role,
                variant,
                scope,
            }
        }
        "derived" if depth < MAX_DERIVATION_DEPTH => {
            let variant = decode_variant(fields)?;
            let source = decode_fields(fields, depth + 1)?;
            RackIdentity::Derived {
                source: Box::new(source),
                variant,
            }
        }
        _ => return None,
    })
}

impl fmt::Display for RackIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// Percent-escape every byte outside `[A-Za-z0-9_.-]`, so `/` never appears
/// inside a field and every string has exactly one canonical spelling.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    if out.is_empty() {
        // An empty field is spelled explicitly so it cannot vanish.
        out.push('%');
    }
    out
}

fn unescape(field: &str) -> Option<String> {
    if field == "%" {
        return Some(String::new());
    }
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = field.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Rack identity failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RackIdentityError {
    /// The same typed identity was allocated twice.
    DuplicateIdentity(RackIdentity),
    /// Two distinct typed identities would alias through one compatibility
    /// key in an untyped rack map.
    CompatibilityKeyCollision {
        key: String,
        existing: RackIdentity,
        incoming: RackIdentity,
    },
    /// One elevation was bound to two different rack owners.
    ContradictoryElevationBinding {
        elevation: String,
        existing: RackIdentity,
        incoming: RackIdentity,
    },
    /// An external encoding is not a canonical v1 rack identity.
    MalformedEncoding(String),
    /// Persisted rack ownership is legacy, of an unknown format, or
    /// inconsistent with its own rows (RT-ARCH-087).
    InvalidPersistedOwnership(String),
}

impl fmt::Display for RackIdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateIdentity(identity) => {
                write!(f, "duplicate typed rack identity: {identity}")
            }
            Self::CompatibilityKeyCollision {
                key,
                existing,
                incoming,
            } => write!(
                f,
                "rack namespace collision: {incoming} and {existing} both derive rack key \
                 '{key}'; resolution refuses to overwrite or alias physical racks"
            ),
            Self::ContradictoryElevationBinding {
                elevation,
                existing,
                incoming,
            } => write!(
                f,
                "contradictory rack elevation reference: elevation '{elevation}' is bound to \
                 {existing} and also referenced by {incoming}; one physical elevation cannot \
                 own two different rack roles"
            ),
            Self::MalformedEncoding(encoded) => {
                write!(
                    f,
                    "'{encoded}' is not a canonical {ENCODING_PREFIX} rack identity"
                )
            }
            Self::InvalidPersistedOwnership(reason) => {
                write!(f, "invalid persisted rack ownership: {reason}")
            }
        }
    }
}

impl std::error::Error for RackIdentityError {}

/// Format identifier of the only accepted persisted rack-ownership form.
pub const RACK_OWNERSHIP_FORMAT: &str = "computwin.rack-ownership/v1";

/// Why a generated rack template has no exact elevation (RT-ARCH-088).
///
/// An absent elevation is a typed fact, like an unknown hardware fact: its
/// children have no U position, and nothing may stack them or report U0.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RackElevationAbsenceReason {
    /// The rack's blades come from an authored tray, but the intent authors
    /// no `endpoints.rack_type`, so no blade bay is an authored fact.
    NoAuthoredRackType,
}

impl fmt::Display for RackElevationAbsenceReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAuthoredRackType => f.write_str("unplaced: no authored rack_type"),
        }
    }
}

/// Typed rack ownership persisted with a structure (RT-ARCH-087).
///
/// Keys are the structure's compatibility spellings. Values are the owners'
/// [`RackIdentity::encode_v1`] encodings. `elevation_bindings` maps a template
/// key to the elevation key it claims. `elevation_absences` maps a template
/// key to the typed reason it has no exact elevation (RT-ARCH-088). A
/// structure without this field has no typed ownership: it is an authored
/// structure, and nothing may recover ownership for it from key spellings. Any
/// `format` other than [`RACK_OWNERSHIP_FORMAT`] is rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedRackOwnership {
    pub format: String,
    pub templates: std::collections::BTreeMap<String, String>,
    pub elevations: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub elevation_bindings: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub elevation_absences: std::collections::BTreeMap<String, RackElevationAbsenceReason>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn tier(index: u32, name: &str) -> RackIdentity {
        RackIdentity::generated(
            GeneratedRackRole::TierSwitch {
                tier_index: index,
                tier_name: name.into(),
            },
            RackVariant::Full,
        )
    }

    fn endpoint(variant: RackVariant) -> RackIdentity {
        RackIdentity::generated(GeneratedRackRole::Endpoint, variant)
    }

    fn all_shapes() -> Vec<RackIdentity> {
        let mut shapes = vec![
            RackIdentity::authored("compute_rack"),
            RackIdentity::authored("odd/id with %escapes"),
            RackIdentity::authored(""),
            endpoint(RackVariant::Full),
            endpoint(RackVariant::Partial { members: 2 }),
            endpoint(RackVariant::EndpointPartial { endpoints: 3 }),
            endpoint(RackVariant::PartialWithEndpoints {
                members: 2,
                endpoints: 1,
            }),
            tier(0, "compute"),
            tier(1, "spine/a"),
            RackIdentity::generated(
                GeneratedRackRole::IntegratedEndpointRouter {
                    family: RackTopologyFamily::Torus,
                    tier_index: 0,
                    tier_name: "compute".into(),
                },
                RackVariant::Full,
            ),
            RackIdentity::Generated {
                role: GeneratedRackRole::TierSwitch {
                    tier_index: 0,
                    tier_name: "leaf".into(),
                },
                variant: RackVariant::Full,
                scope: RackScope::Scoped("hall_1".into()),
            },
            RackIdentity::derived(
                RackIdentity::authored("r10"),
                RackVariant::EndpointPartial { endpoints: 1 },
            ),
            RackIdentity::derived(tier(0, "leaf"), RackVariant::Partial { members: 1 }),
            RackIdentity::derived(
                RackIdentity::derived(
                    RackIdentity::authored("r10"),
                    RackVariant::EndpointPartial { endpoints: 2 },
                ),
                RackVariant::Partial { members: 1 },
            ),
        ];
        for family in [
            RackTopologyFamily::Clos,
            RackTopologyFamily::InfiniBand,
            RackTopologyFamily::Dragonfly,
            RackTopologyFamily::Torus,
            RackTopologyFamily::Hypercube,
        ] {
            for role in [
                FamilyRackRole::DragonflyGroupSwitch,
                FamilyRackRole::HypercubeSwitch,
                FamilyRackRole::TorusRouter,
                FamilyRackRole::TorusSwitch,
            ] {
                shapes.push(RackIdentity::generated(
                    GeneratedRackRole::Family { family, role },
                    RackVariant::Partial { members: 1 },
                ));
            }
        }
        shapes
    }

    #[test]
    fn v1_encoding_round_trips_and_is_injective() {
        let shapes = all_shapes();
        let mut encodings = BTreeSet::new();
        for identity in &shapes {
            let encoded = identity.encode_v1();
            assert_eq!(
                &RackIdentity::decode_v1(&encoded).unwrap(),
                identity,
                "{encoded}"
            );
            assert!(encodings.insert(encoded.clone()), "non-injective {encoded}");
        }
        assert_eq!(encodings.len(), shapes.len());
    }

    #[test]
    fn v1_decoding_rejects_noncanonical_and_foreign_spellings() {
        for bad in [
            "compute_rack",
            "racktwin.rack-id/v1/generated/endpoint/full/fabric",
            "computwin.rack-id/v2/generated/endpoint/full/fabric",
            "computwin.rack-id/v1/generated/endpoint/full",
            "computwin.rack-id/v1/generated/endpoint/full/fabric/extra",
            "computwin.rack-id/v1/generated/tier-switch/01/leaf/full/fabric",
            "computwin.rack-id/v1/authored/a%2fb",
            "computwin.rack-id/v1/authored/a%2",
            "computwin.rack-id/v1/generated/family/torus/unknown/full/fabric",
            "computwin.rack-id/v1/derived/partial/1",
            "computwin.rack-id/v1/derived/bogus/1/authored/r10",
            "computwin.rack-id/v1/derived/partial/1/authored/r10/extra",
        ] {
            assert!(RackIdentity::decode_v1(bad).is_err(), "{bad}");
        }
        let mut deep = RackIdentity::authored("r");
        for _ in 0..=MAX_DERIVATION_DEPTH {
            deep = RackIdentity::derived(deep, RackVariant::Partial { members: 1 });
        }
        assert!(RackIdentity::decode_v1(&deep.encode_v1()).is_err());
    }

    #[test]
    fn compatibility_keys_preserve_existing_spellings() {
        assert_eq!(
            endpoint(RackVariant::Full).compatibility_key(),
            "compute_rack"
        );
        assert_eq!(
            endpoint(RackVariant::Partial { members: 2 }).compatibility_key(),
            "compute_rack_partial_2"
        );
        assert_eq!(
            endpoint(RackVariant::EndpointPartial { endpoints: 3 }).compatibility_key(),
            "compute_rack_endpoint_partial_3"
        );
        assert_eq!(
            endpoint(RackVariant::PartialWithEndpoints {
                members: 2,
                endpoints: 1
            })
            .compatibility_key(),
            "compute_rack_partial_2_endpoints_1"
        );
        assert_eq!(tier(1, "spine").compatibility_key(), "spine_rack");
        assert_eq!(
            RackIdentity::generated(
                GeneratedRackRole::Family {
                    family: RackTopologyFamily::Torus,
                    role: FamilyRackRole::TorusRouter
                },
                RackVariant::Partial { members: 3 }
            )
            .compatibility_key(),
            "torus_router_rack_partial_3"
        );
        assert_eq!(
            RackIdentity::derived(
                RackIdentity::authored("r10"),
                RackVariant::EndpointPartial { endpoints: 2 }
            )
            .compatibility_key(),
            "r10__partial_2"
        );
        assert_eq!(
            RackIdentity::derived(tier(0, "leaf"), RackVariant::Partial { members: 1 })
                .compatibility_key(),
            "leaf_rack__members_1"
        );
    }

    #[test]
    fn base_identity_strips_only_the_population_variant() {
        let partial = endpoint(RackVariant::Partial { members: 2 });
        assert_eq!(partial.base(), endpoint(RackVariant::Full));
        let derived = RackIdentity::derived(
            RackIdentity::authored("r10"),
            RackVariant::EndpointPartial { endpoints: 1 },
        );
        assert_eq!(derived.base(), RackIdentity::authored("r10"));
        let scoped = RackIdentity::Generated {
            role: GeneratedRackRole::Endpoint,
            variant: RackVariant::Partial { members: 1 },
            scope: RackScope::Scoped("h".into()),
        };
        assert_eq!(
            scoped.base(),
            RackIdentity::Generated {
                role: GeneratedRackRole::Endpoint,
                variant: RackVariant::Full,
                scope: RackScope::Scoped("h".into()),
            }
        );
    }
}
