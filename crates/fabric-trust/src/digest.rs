//! Cryptographic bindings for resolved-design certificates.
//!
//! JSON-backed artifacts use a deterministic representation with recursively
//! sorted object keys. GraphIR uses a manifest of sorted relative paths, byte
//! lengths, and SHA-256 content digests. Trust artifacts are excluded from the
//! graph manifest so persisting a certificate cannot change the value that the
//! certificate binds.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use fabric_graph::{FabricGraph, GraphArtifactSnapshot};
use fabric_model::breakout::ConnectorSpec;
use fabric_model::{FabricDef, MaterializedView};
use serde::ser::{
    SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant,
};
use serde::{Serialize, Serializer};
use sha2::{Digest, Sha256};

/// Failure to construct a deterministic cryptographic artifact binding.
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    #[error("failed to serialize {artifact} as canonical JSON: {source}")]
    CanonicalJson {
        artifact: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to read GraphIR artifact {path}: {source}")]
    GraphArtifactIo {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("GraphIR artifact path is not valid UTF-8: {path:?}")]
    NonUtf8GraphArtifactPath { path: PathBuf },
    #[error("GraphIR contains unsupported non-file artifact entry: {path}")]
    UnsupportedGraphArtifact { path: PathBuf },
    #[error("GraphIR artifact is too large to encode its byte length: {path}")]
    GraphArtifactTooLarge { path: PathBuf },
}

/// SHA-256 with the certificate's explicit algorithm prefix.
pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let hex = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("sha256:{hex}")
}

/// Wrap any serde serializer so non-finite floating-point values fail instead
/// of being silently represented as JSON `null`.
///
/// `serde_json` deliberately serializes NaN and infinities as `null`. That is
/// useful for permissive JSON output, but it is not an injective trust
/// identity: `Option::None` and `Option::Some(f64::NAN)` can otherwise produce
/// the same canonical bytes. Every nested value is routed back through this
/// wrapper, including sequence elements and map keys/values.
struct RejectNonFiniteJson<'a, T: ?Sized>(&'a T);

impl<T: Serialize + ?Sized> Serialize for RejectNonFiniteJson<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(RejectNonFiniteSerializer(serializer))
    }
}

struct RejectNonFiniteSerializer<S>(S);

struct RejectNonFiniteCompound<C>(C);

impl<S: Serializer> Serializer for RejectNonFiniteSerializer<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = RejectNonFiniteCompound<S::SerializeSeq>;
    type SerializeTuple = RejectNonFiniteCompound<S::SerializeTuple>;
    type SerializeTupleStruct = RejectNonFiniteCompound<S::SerializeTupleStruct>;
    type SerializeTupleVariant = RejectNonFiniteCompound<S::SerializeTupleVariant>;
    type SerializeMap = RejectNonFiniteCompound<S::SerializeMap>;
    type SerializeStruct = RejectNonFiniteCompound<S::SerializeStruct>;
    type SerializeStructVariant = RejectNonFiniteCompound<S::SerializeStructVariant>;

    fn serialize_bool(self, value: bool) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_bool(value)
    }

    fn serialize_i8(self, value: i8) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_i8(value)
    }

    fn serialize_i16(self, value: i16) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_i16(value)
    }

    fn serialize_i32(self, value: i32) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_i32(value)
    }

    fn serialize_i64(self, value: i64) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_i64(value)
    }

    fn serialize_i128(self, value: i128) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_i128(value)
    }

    fn serialize_u8(self, value: u8) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_u8(value)
    }

    fn serialize_u16(self, value: u16) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_u16(value)
    }

    fn serialize_u32(self, value: u32) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_u32(value)
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_u64(value)
    }

    fn serialize_u128(self, value: u128) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_u128(value)
    }

    fn serialize_f32(self, value: f32) -> Result<Self::Ok, Self::Error> {
        if !value.is_finite() {
            return Err(<S::Error as serde::ser::Error>::custom(
                "non-finite f32 cannot be represented in a canonical JSON identity",
            ));
        }
        self.0.serialize_f32(value)
    }

    fn serialize_f64(self, value: f64) -> Result<Self::Ok, Self::Error> {
        if !value.is_finite() {
            return Err(<S::Error as serde::ser::Error>::custom(
                "non-finite f64 cannot be represented in a canonical JSON identity",
            ));
        }
        self.0.serialize_f64(value)
    }

    fn serialize_char(self, value: char) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_char(value)
    }

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_str(value)
    }

    fn serialize_bytes(self, value: &[u8]) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_bytes(value)
    }

    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_none()
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_some(&RejectNonFiniteJson(value))
    }

    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_unit()
    }

    fn serialize_unit_struct(self, name: &'static str) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_unit_struct(name)
    }

    fn serialize_unit_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        self.0.serialize_unit_variant(name, variant_index, variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.0
            .serialize_newtype_struct(name, &RejectNonFiniteJson(value))
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.0
            .serialize_newtype_variant(name, variant_index, variant, &RejectNonFiniteJson(value))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        self.0.serialize_seq(len).map(RejectNonFiniteCompound)
    }

    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.0.serialize_tuple(len).map(RejectNonFiniteCompound)
    }

    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.0
            .serialize_tuple_struct(name, len)
            .map(RejectNonFiniteCompound)
    }

    fn serialize_tuple_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        self.0
            .serialize_tuple_variant(name, variant_index, variant, len)
            .map(RejectNonFiniteCompound)
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        self.0.serialize_map(len).map(RejectNonFiniteCompound)
    }

    fn serialize_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        self.0
            .serialize_struct(name, len)
            .map(RejectNonFiniteCompound)
    }

    fn serialize_struct_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        self.0
            .serialize_struct_variant(name, variant_index, variant, len)
            .map(RejectNonFiniteCompound)
    }

    fn collect_str<T: std::fmt::Display + ?Sized>(
        self,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.0.collect_str(value)
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }
}

impl<C: SerializeSeq> SerializeSeq for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.0.serialize_element(&RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeTuple> SerializeTuple for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.0.serialize_element(&RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeTupleStruct> SerializeTupleStruct for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.0.serialize_field(&RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeTupleVariant> SerializeTupleVariant for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.0.serialize_field(&RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeMap> SerializeMap for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        self.0.serialize_key(&RejectNonFiniteJson(key))
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.0.serialize_value(&RejectNonFiniteJson(value))
    }

    fn serialize_entry<K: Serialize + ?Sized, V: Serialize + ?Sized>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), Self::Error> {
        self.0
            .serialize_entry(&RejectNonFiniteJson(key), &RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeStruct> SerializeStruct for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.0.serialize_field(key, &RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

impl<C: SerializeStructVariant> SerializeStructVariant for RejectNonFiniteCompound<C> {
    type Ok = C::Ok;
    type Error = C::Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.0.serialize_field(key, &RejectNonFiniteJson(value))
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.0.end()
    }
}

fn canonical_json_bytes<T: Serialize + ?Sized>(
    artifact: &'static str,
    value: &T,
) -> Result<Vec<u8>, DigestError> {
    fabric_model::canonical_json::to_vec(value)
        .map_err(|source| DigestError::CanonicalJson { artifact, source })
}

fn canonical_json_digest<T: Serialize + ?Sized>(
    artifact: &'static str,
    value: &T,
) -> Result<String, DigestError> {
    canonical_json_bytes(artifact, value).map(|bytes| sha256_bytes(&bytes))
}

struct Sha256Writer<'a>(&'a mut Sha256);

impl Write for Sha256Writer<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn streaming_typed_json_digest<T: Serialize + ?Sized>(
    artifact: &'static str,
    value: &T,
) -> Result<String, DigestError> {
    let mut hasher = Sha256::new();
    serde_json::to_writer(Sha256Writer(&mut hasher), &RejectNonFiniteJson(value))
        .map_err(|source| DigestError::CanonicalJson { artifact, source })?;
    let hex = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(format!("sha256:{hex}"))
}

/// Bind the complete connector catalog that defines physical position capacity,
/// active Tx/Rx pairs, and unused/reserved positions.
///
pub fn connector_catalog_digest(
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<String, DigestError> {
    canonical_json_digest("ConnectorCatalog", catalog)
}

/// Exact canonical JSON bytes whose SHA-256 is [`connector_catalog_digest`].
///
/// GraphIR retains these bytes beside its connector profile table so
/// a reopened graph can check the commitment without a process default
/// (RT-ARCH-089).
pub fn connector_catalog_canonical_json(
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result<Vec<u8>, DigestError> {
    canonical_json_bytes("ConnectorCatalog", catalog)
}

/// Wire tag of the one FabricDef canonical digest schema this crate produces and verifies. It
/// names the canonical JSON of the persisted FabricDef (RT-ARCH-775), with exact nanometer cable
/// lengths (RT-ARCH-797) and the power network and conductor end faces a check over the built
/// model reads (RT-ARCH-799), for every design: the schema does not depend on which features a
/// design uses.
pub const FABRIC_DEF_DIGEST_TAG: &str = "computwin.fabric-def-digest.v1";

/// Digest algorithms used by self-describing trust identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrustDigestAlgorithm {
    Sha256,
}

impl TrustDigestAlgorithm {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
        }
    }
}

/// Self-describing `(digest_schema, algorithm, digest)` FabricDef identity.
///
/// The display form is `<schema-tag>:<algorithm>:<64 lowercase hex>`, for
/// example `computwin.fabric-def-digest.v1:sha256:<hex>`. Parsing is strict: any other
/// schema produces a typed [`FabricDefIdentityError`] instead of being guessed from hash bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FabricDefIdentity {
    algorithm: TrustDigestAlgorithm,
    hex: String,
}

impl FabricDefIdentity {
    pub fn algorithm(&self) -> TrustDigestAlgorithm {
        self.algorithm
    }

    /// Lowercase hexadecimal digest bytes.
    pub fn hex(&self) -> &str {
        &self.hex
    }

    /// The bare `sha256:<hex>` form used inside schema-versioned receipts.
    pub fn bare_digest(&self) -> String {
        format!("{}:{}", self.algorithm.tag(), self.hex)
    }

    fn from_bare(bare: &str) -> Result<Self, FabricDefIdentityError> {
        let Some((algorithm, hex)) = bare.split_once(':') else {
            return Err(FabricDefIdentityError::Malformed {
                value: bare.to_owned(),
                reason: "missing algorithm separator".into(),
            });
        };
        let algorithm = match algorithm {
            "sha256" => TrustDigestAlgorithm::Sha256,
            other => {
                return Err(FabricDefIdentityError::UnsupportedAlgorithm {
                    algorithm: other.to_owned(),
                })
            }
        };
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(FabricDefIdentityError::Malformed {
                value: bare.to_owned(),
                reason: "digest must be exactly 64 lowercase hexadecimal characters".into(),
            });
        }
        Ok(Self {
            algorithm,
            hex: hex.to_owned(),
        })
    }
}

impl std::fmt::Display for FabricDefIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{FABRIC_DEF_DIGEST_TAG}:{}:{}",
            self.algorithm.tag(),
            self.hex
        )
    }
}

impl std::str::FromStr for FabricDefIdentity {
    type Err = FabricDefIdentityError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let Some((tag, bare)) = value.split_once(':') else {
            return Err(FabricDefIdentityError::Malformed {
                value: value.to_owned(),
                reason: "missing digest schema tag".into(),
            });
        };
        if tag != FABRIC_DEF_DIGEST_TAG {
            // A digest algorithm tag alone (`sha256`) is a bare digest, which has no schema.
            if !tag.contains("fabric-def") {
                return Err(FabricDefIdentityError::Malformed {
                    value: value.to_owned(),
                    reason: "a bare digest has no FabricDef schema; refuse to guess".into(),
                });
            }
            return Err(FabricDefIdentityError::UnsupportedSchema {
                found: tag.to_owned(),
            });
        }
        Self::from_bare(bare)
    }
}

impl Serialize for FabricDefIdentity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for FabricDefIdentity {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

/// Typed FabricDef identity parse and verification failures.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FabricDefIdentityError {
    #[error("{}", fabric_model::format_id::unsupported_format(
        "FabricDef digest",
        .found,
        FABRIC_DEF_DIGEST_TAG
    ))]
    UnsupportedSchema { found: String },
    #[error("FabricDef digest algorithm {algorithm:?} is unsupported")]
    UnsupportedAlgorithm { algorithm: String },
    #[error("FabricDef identity {value:?} is malformed: {reason}")]
    Malformed { value: String, reason: String },
    #[error("FabricDef could not be canonicalized: {reason}")]
    Canonicalize { reason: String },
    #[error("FabricDef identity mismatch: expected {expected}, recomputed {actual}")]
    Mismatch { expected: String, actual: String },
}

/// Compute the self-describing FabricDef identity under the one schema.
pub fn fabric_def_identity(fabric: &FabricDef) -> Result<FabricDefIdentity, DigestError> {
    let bare = fabric_def_digest(fabric)?;
    Ok(FabricDefIdentity::from_bare(&bare)
        .expect("this crate always emits well-formed sha256 digests"))
}

/// Recompute `identity` under the one digest schema and compare exactly.
pub fn verify_fabric_def_identity(
    fabric: &FabricDef,
    identity: &FabricDefIdentity,
) -> Result<(), FabricDefIdentityError> {
    let actual =
        fabric_def_identity(fabric).map_err(|error| FabricDefIdentityError::Canonicalize {
            reason: error.to_string(),
        })?;
    if &actual != identity {
        return Err(FabricDefIdentityError::Mismatch {
            expected: identity.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(())
}

/// `$digest_domain` of the FabricDef identity.
pub const FABRIC_DEF_DIGEST_DOMAIN: &str = "computwin.fabric-def-digest";
/// The `schema_version` member of the FabricDef identity's canonical JSON.
const FABRIC_DEF_DIGEST_SCHEMA_VERSION: u32 = 1;

/// Write the FabricDef identity's canonical JSON (RT-ARCH-775): the persisted
/// serde form of `fabric` plus `$digest_domain` and `schema_version`, through
/// `fabric_model::canonical_json`, members in UTF-8 key order. A member is
/// omitted exactly when serde's `skip_serializing_if` omits it, so the bytes
/// equal the canonical JSON of the persisted serde value with the two
/// members inserted. The runtime caches `hierarchy_node_kinds` and
/// `components` are `#[serde(skip)]` and excluded. Destructuring is
/// exhaustive, so a new field cannot silently escape the identity.
fn write_fabric_def<W: Write>(
    fabric: &FabricDef,
    schema_version: u32,
    writer: W,
) -> serde_json::Result<W> {
    let FabricDef {
        format,
        required_reachability_domains,
        domain_terminal_protocols,
        source_origins,
        device_hardware_facts,
        component_stand_ins,
        component_omissions,
        device_rack_placements,
        rack_face_geometry,
        port_faces,
        port_faceplate_labels,
        rack_elevation_absences,
        internal_topology,
        power_network,
        end_faces,
        device_geometry,
        authored_connectors,
        name,
        groups,
        switches,
        computes,
        connections,
        bundles,
        connectors,
        cable_assemblies,
        binary_cable_position_maps,
        racks,
        rack_equipment,
        panels,
        transceivers,
        auxiliary_switch_kinds,
        topology_scopes,
        dedicated_leaf_row_ordinals,
        switch_tiers,
        facility,
        pathways,
        power_domains,
        route_policies,
        cable_route_assignments,
        cable_classes,
        cable_overrides,
        trunk_overrides,
        hierarchy_node_kinds: _,
        graph_hierarchy,
        components: _,
    } = fabric;
    let mut object = fabric_model::canonical_json::ObjectWriter::new(writer)?;
    macro_rules! map {
        ($key:literal, $value:expr) => {
            if !$value.is_empty() {
                object.member($key, $value)?;
            }
        };
    }
    macro_rules! sparse_seq {
        ($key:literal, $value:expr) => {
            if !$value.is_empty() {
                object.member_seq($key, $value)?;
            }
        };
    }
    macro_rules! option {
        ($key:literal, $value:expr) => {
            if let Some(value) = $value {
                object.member($key, value)?;
            }
        };
    }
    object.member("$digest_domain", FABRIC_DEF_DIGEST_DOMAIN)?;
    sparse_seq!("authored_connectors", authored_connectors);
    map!("auxiliary_switch_kinds", auxiliary_switch_kinds);
    map!("binary_cable_position_maps", binary_cable_position_maps);
    object.member_seq("bundles", bundles)?;
    sparse_seq!("cable_assemblies", cable_assemblies);
    map!("cable_classes", cable_classes);
    sparse_seq!("cable_overrides", cable_overrides);
    sparse_seq!("cable_route_assignments", cable_route_assignments);
    map!("component_omissions", component_omissions);
    map!("component_stand_ins", component_stand_ins);
    object.member_seq("computes", computes)?;
    object.member_seq("connections", connections)?;
    object.member_seq("connectors", connectors)?;
    map!("dedicated_leaf_row_ordinals", dedicated_leaf_row_ordinals);
    map!("device_geometry", device_geometry);
    map!("device_hardware_facts", device_hardware_facts);
    map!("device_rack_placements", device_rack_placements);
    map!("domain_terminal_protocols", domain_terminal_protocols);
    sparse_seq!("end_faces", end_faces);
    option!("facility", facility);
    object.member("format", format)?;
    sparse_seq!("graph_hierarchy", graph_hierarchy);
    object.member_seq("groups", groups)?;
    option!("internal_topology", internal_topology);
    object.member("name", name)?;
    object.member_seq("panels", panels)?;
    sparse_seq!("pathways", pathways);
    map!("port_faceplate_labels", port_faceplate_labels);
    map!("port_faces", port_faces);
    sparse_seq!("power_domains", power_domains);
    if !power_network.is_empty() {
        object.member("power_network", power_network)?;
    }
    map!("rack_elevation_absences", rack_elevation_absences);
    sparse_seq!("rack_equipment", rack_equipment);
    map!("rack_face_geometry", rack_face_geometry);
    object.member_seq("racks", racks)?;
    map!(
        "required_reachability_domains",
        required_reachability_domains
    );
    sparse_seq!("route_policies", route_policies);
    object.member("schema_version", &schema_version)?;
    option!("source_origins", source_origins);
    sparse_seq!("switch_tiers", switch_tiers);
    object.member_seq("switches", switches)?;
    map!("topology_scopes", topology_scopes);
    object.member_seq("transceivers", transceivers)?;
    sparse_seq!("trunk_overrides", trunk_overrides);
    object.finish()
}

/// The exact canonical JSON bytes whose SHA-256 is the FabricDef identity.
pub fn fabric_def_canonical_json(fabric: &FabricDef) -> Result<Vec<u8>, DigestError> {
    write_fabric_def(fabric, FABRIC_DEF_DIGEST_SCHEMA_VERSION, Vec::new()).map_err(|source| {
        DigestError::CanonicalJson {
            artifact: "FabricDef",
            source,
        }
    })
}

fn fabric_def_digest(fabric: &FabricDef) -> Result<String, DigestError> {
    let mut hasher = Sha256::new();
    write_fabric_def(
        fabric,
        FABRIC_DEF_DIGEST_SCHEMA_VERSION,
        Sha256Writer(&mut hasher),
    )
    .map_err(|source| DigestError::CanonicalJson {
        artifact: "FabricDef",
        source,
    })?;
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

/// Bind the complete typed materialized view consumed by trusted egress.
pub fn materialized_view_digest(view: &MaterializedView) -> Result<String, DigestError> {
    // Materialized views can contain millions of physical rows. Their typed
    // serialization has deterministic struct/sequence order and BTreeMap
    // ordering, so hash it directly instead of constructing a second full
    // serde_json::Value tree in memory.
    streaming_typed_json_digest("MaterializedView", view)
}

#[derive(Serialize)]
struct GraphArtifactManifest {
    schema_version: u32,
    files: Vec<GraphArtifactManifestEntry>,
}

#[derive(Serialize)]
struct GraphArtifactManifestEntry {
    path: String,
    size: u64,
    sha256: String,
}

fn io_error(path: impl Into<PathBuf>, source: std::io::Error) -> DigestError {
    DigestError::GraphArtifactIo {
        path: path.into(),
        source,
    }
}

fn relative_artifact_path(relative: &Path) -> Result<String, DigestError> {
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err(DigestError::UnsupportedGraphArtifact {
                path: relative.to_path_buf(),
            });
        };
        parts.push(
            component
                .to_str()
                .ok_or_else(|| DigestError::NonUtf8GraphArtifactPath {
                    path: relative.to_path_buf(),
                })?,
        );
    }
    Ok(parts.join("/"))
}

fn excluded_graph_artifact(relative: &Path) -> bool {
    relative == Path::new("lower.receipt.json")
        || matches!(
            relative.components().next(),
            Some(Component::Normal(component)) if component == "trust" || component == "query-index"
        )
}

/// Bind every exact persisted GraphIR artifact byte through a sorted manifest.
///
/// Paths are relative and normalized with `/`, so moving the graph directory
/// does not change its digest. `trust/` and the root-level
/// `lower.receipt.json` are excluded to prevent receipt self-reference, and `query-index/`, the
/// cache a reader (`computwin target`, the MCP worker) derives and writes beside a model after
/// the build, is excluded because it is not part of the graph (RT-ARCH-875).
pub fn graph_artifact_digest(graph: &FabricGraph) -> Result<String, DigestError> {
    graph_artifact_snapshot_digest(graph.artifact_dir(), graph.artifact_snapshot())
}

/// Bind the exact files held by a snapshot. The digest verifies bytes and
/// identities without admitting the contents as a usable graph.
pub fn graph_artifact_snapshot_digest(
    artifact_dir: &Path,
    snapshot: &GraphArtifactSnapshot,
) -> Result<String, DigestError> {
    let mut entries = Vec::new();
    for snapshot_entry in snapshot.entries() {
        let relative = snapshot_entry.relative_path();
        if excluded_graph_artifact(relative) || snapshot_entry.is_directory() {
            continue;
        }
        let Some(file) = snapshot_entry.file() else {
            return Err(DigestError::UnsupportedGraphArtifact {
                path: relative.to_path_buf(),
            });
        };
        let path = relative_artifact_path(relative)?;
        let absolute = artifact_dir.join(relative);
        let (size, sha256) = file
            .sha256_digest()
            .map_err(|source| io_error(absolute, source))?;
        entries.push(GraphArtifactManifestEntry { path, size, sha256 });
    }

    canonical_json_digest(
        "GraphIR artifact manifest",
        &GraphArtifactManifest {
            schema_version: 1,
            files: entries,
        },
    )
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Error, ErrorKind, Read};

    use serde::Serialize;

    use super::*;
    use serde_json::Value;

    fn compatibility_fabric() -> FabricDef {
        let mut fabric: FabricDef = serde_json::from_value(serde_json::json!({
            "format": "computwin.fabric-def.v1",
            "name": "canonical-v1-compatibility",
            "groups": [{
                "name": "g0",
                "switches": [{
                    "name": "leaf0", "path": "g0.leaf0", "tier": "leaf", "num_ports": 1,
                    "ports": [{"index": 0, "path": "g0.leaf0.p0", "direction": "Down"}],
                    "location": {"building": 1, "room": 2, "row": 3, "rack": 4, "slot": 5},
                    "position_3d": {"x": 0.375, "y": 1.8259999999999998, "z": -0.0},
                    "part": null, "height_u": 2
                }],
                "computes": [{
                    "name": "host0", "path": "g0.host0", "num_nics": 1,
                    "ports": [{"index": 0, "path": "g0.host0.nic0", "direction": "Up"}],
                    "num_nvlink_ports": 1,
                    "nvlink_ports": [{"index": 1, "path": "g0.host0.nv0", "direction": "Fabric"}],
                    "location": null, "position_3d": null, "part": null, "height_u": 4
                }]
            }],
            "switches": [],
            "computes": [],
            "connections": [{
                "src_path": "g0.leaf0.p0", "dst_path": "g0.host0.nic0", "positions": 2,
                "length_nm": 1230000000, "cable_name": "cable0", "segment_cable_ids": ["segment0"],
                "bundle_name": "bundle0", "medium": "fiber", "mate_key": "mate0",
                "polarity": "TypeB"
            }],
            "bundles": [{
                "name": "bundle0", "bundle_type": "CableTray",
                "description": "bundle", "location": "row0"
            }],
            "connectors": [{
                "id": "connector0", "connector_type": "Mpo8", "bind_port": "g0.leaf0.p0",
                "parent": "optic0", "parent_index": 0,
                "position": {"x": 1.0, "y": 2.0, "z": 3.0}, "mate_key": "mate0",
                "bundle_name": "bundle0", "label": "A", "label_positions": "{pos}",
                "length_m": 1.8259999999999998, "part": null, "medium": "fiber"
            }],
            "racks": [{
                "id": "rack0", "row": "row0", "position": 1,
                "position_3d": {"x": 1.0, "y": 2.0, "z": 3.0},
                "rack_type": "42U", "template": "rack-template", "part": null
            }],
            "panels": [{
                "id": "panel0", "rack_id": "rack0", "positions": 2,
                "connector_type": "Mpo8", "panel_type": "test", "label": "P",
                "position_3d": {"x": 1.0, "y": 2.0, "z": 3.0}, "height_u": 1,
                "part": null,
                "modules": [{
                    "manufacturer": "m", "part_number": "pn", "sku": "s", "vendor": "v",
                    "model": "model", "description": "d", "uom": "ea", "qty": 1,
                    "tags": ["tag"], "unit_price": 1.8259999999999998, "currency": "USD"
                }],
                "accessories": [], "template": "panel-template",
                "wiring": {"type": "shuffle", "mapping": [1, 0]},
                "front_connector": "Mpo8", "back_connector": "LcDuplex", "back_positions": 2
            }],
            "transceivers": [{
                "id": "optic0", "catalog_ref": "catalog.optic", "form_factor": "OSFP",
                "capacity_bps": 800_000_000_000u64, "bind_port": "g0.leaf0.p0",
                "connector_ids": ["connector0"], "connector_types": ["Mpo8"],
                "connector_lane_ports": [["g0.leaf0.p0"]], "device_path": "g0.leaf0",
                "port_index": 0, "port_label": "0", "part": null
            }],
            "auxiliary_switch_kinds": {"g0.gpu0": "gpu"},
            "facility": {
                "units": "m",
                "rooms": [{
                    "id": "room0", "name": "Room", "height_m": 4.5,
                    "bounds": {"min": [0.0, 0.0, 0.0], "max": [10.0, 20.0, 5.0]}
                }],
                "obstacles": [
                    {"id": "circle", "room": "room0", "kind": "column",
                     "shape": {"type": "circle", "center": [1.0, 2.0], "radius_m": 0.5},
                     "keepout_m": 0.1, "blocks_pathways": true, "description": "c", "source": "s"},
                    {"id": "rect", "kind": "wall",
                     "shape": {"type": "rect", "min": [0.0, 0.0], "max": [1.0, 2.0]},
                     "blocks_pathways": false},
                    {"id": "poly", "kind": "keepout",
                     "shape": {"type": "polygon", "points": [[0.0, 0.0], [1.0, 1.0]]},
                     "blocks_pathways": true},
                    {"id": "box", "kind": "equipment",
                     "shape": {"type": "box", "min": [0.0, 0.0, 0.0], "max": [1.0, 2.0, 3.0]},
                     "blocks_pathways": true}
                ],
                "imports": [{"id": "cad", "type": "dxf", "path": "room.dxf", "layer": "L1", "source": "authored"}]
            },
            "pathways": [{
                "id": "path0", "name": "tray0", "type": "tray", "description": "main",
                "room": "room0", "max_kg_per_m": 10.5, "max_fill_ratio": 0.5,
                "segments": [{
                    "id": "seg0", "from": "a", "to": "b", "polyline": [[0.0, 0.0, 0.0], [1.0, 2.0, 3.0]],
                    "max_kg_per_m": 9.0, "max_bundle_kg_per_m": 4.0, "max_fill_ratio": 0.4,
                    "split_policy": "manual", "blocked": true, "blocked_by": ["box"],
                    "allowed_cable_classes": ["fiber"], "route_cost": 2.5
                }]
            }],
            "power_domains": [{
                "id": "power0", "name": "Power", "max_kw": 42.5, "selector": "rack0",
                "members": ["g0.host0"], "source": "authored"
            }],
            "route_policies": [{
                "id": "route0", "objective": "lowest_load", "avoid_obstacles": true,
                "avoid_blocked_segments": false, "max_length_m": 100.0,
                "preferred_pathways": ["path0"], "prohibited_pathways": ["path1"]
            }],
            "cable_classes": {"fiber": {
                "strands": 2, "connector_type": "Mpo8", "media": "fiber",
                "weight_kg_per_m": 0.1, "diameter_mm": 3.0, "bend_radius_m": 0.03,
                "source": "manufacturer"
            }},
            "cable_overrides": [{
                "selector": "cable0", "cable_class": "fiber", "weight_kg_per_m": 0.2,
                "source": "measured"
            }],
            "trunk_overrides": [{"selector": "bundle0", "weight_kg_per_m": 1.0, "source": "measured"}],
            "graph_hierarchy": [{
                "local_id": "rack0", "path": "rack0", "parent_path": null, "kind": "rack",
                "sibling_order": 0, "traversal_order": 0
            }]
        }))
        .expect("complete compatibility fixture must deserialize");
        fabric
            .hierarchy_node_kinds
            .insert("rack0".into(), fabric_model::schema::NodeKind::Rack);
        fabric
    }

    fn count_key(value: &Value, key: &str) -> usize {
        match value {
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| usize::from(k == key) + count_key(v, key))
                .sum(),
            Value::Array(items) => items.iter().map(|v| count_key(v, key)).sum(),
            _ => 0,
        }
    }

    /// RT-ARCH-775: the digest encodes every persisted member once beside its
    /// domain and version; the runtime `hierarchy_node_kinds` cache is absent.
    #[test]
    fn the_digest_encodes_every_persisted_field_exactly_once() {
        let mut fabric = compatibility_fabric();
        fabric
            .domain_terminal_protocols
            .insert("spine/p0".to_owned(), vec!["ethernet".to_owned()]);
        let canonical: Value =
            serde_json::from_slice(&fabric_def_canonical_json(&fabric).unwrap()).unwrap();
        for key in [
            "domain_terminal_protocols",
            "graph_hierarchy",
            "schema_version",
            "$digest_domain",
            "format",
        ] {
            assert_eq!(
                count_key(&canonical, key),
                1,
                "{key} must be encoded exactly once"
            );
        }
        assert_eq!(count_key(&canonical, "persisted_fields"), 0);
        assert_eq!(count_key(&canonical, "hierarchy_node_kinds"), 0);
        let persisted = serde_json::to_value(&fabric).unwrap();
        let mut expected = persisted
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        expected.extend(["schema_version", "$digest_domain"].map(String::from));
        let canonical = canonical.as_object().unwrap();
        assert_eq!(
            canonical
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>(),
            expected
        );
        assert_eq!(
            canonical["domain_terminal_protocols"],
            persisted["domain_terminal_protocols"]
        );
        assert_eq!(canonical["graph_hierarchy"], persisted["graph_hierarchy"]);
        assert_eq!(canonical["schema_version"], 1);
        assert_eq!(canonical["$digest_domain"], "computwin.fabric-def-digest");
    }

    #[test]
    fn the_digest_is_domain_separated_and_binds_hierarchy_rows() {
        let fabric = compatibility_fabric();
        let baseline = fabric_def_identity(&fabric).unwrap().bare_digest();
        let digest = |fabric: &FabricDef| fabric_def_identity(fabric).unwrap().bare_digest();
        assert_eq!(baseline, digest(&fabric.clone()));

        // Runtime node kinds are not persisted, so they are not bound.
        let mut kinds = fabric.clone();
        kinds
            .hierarchy_node_kinds
            .insert("rack0".into(), fabric_model::schema::NodeKind::Row);
        assert_eq!(baseline, digest(&kinds));

        let mut rows = fabric.clone();
        rows.graph_hierarchy[0].traversal_order = 7;
        assert_ne!(baseline, digest(&rows));

        let mut plane = fabric.clone();
        plane.graph_hierarchy[0].kind = fabric_model::schema::NodeKind::Plane;
        plane.graph_hierarchy[0].logical_plane_ordinal = Some(1);
        let mut other_plane = plane.clone();
        other_plane.graph_hierarchy[0].logical_plane_ordinal = Some(2);
        assert_ne!(digest(&plane), digest(&other_plane));

        let mut renamed = fabric.clone();
        renamed.name = "other".into();
        assert_ne!(baseline, digest(&renamed));

        // The runtime component cache is not semantic.
        let mut cache = fabric.clone();
        cache.rebuild_components();
        assert_eq!(baseline, digest(&cache));
    }

    #[test]
    fn the_digest_is_sha256_over_its_canonical_byte_stream() {
        for fabric in [FabricDef::default(), compatibility_fabric()] {
            assert_eq!(
                fabric_def_identity(&fabric).unwrap().bare_digest(),
                sha256_bytes(&fabric_def_canonical_json(&fabric).unwrap())
            );
        }
    }

    #[test]
    fn sha256_bytes_matches_standard_vector() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[derive(Serialize)]
    struct ObjectOrder<'a> {
        z: &'a str,
        a: &'a str,
    }

    /// RT-ARCH-775 guard: the GraphIR artifact manifest bytes are a receipt
    /// commitment, so the shared writer must reproduce them exactly.
    #[test]
    fn graph_manifest_canonical_bytes_are_pinned() {
        let bytes = canonical_json_bytes(
            "GraphIR artifact manifest",
            &GraphArtifactManifest {
                schema_version: 1,
                files: vec![GraphArtifactManifestEntry {
                    path: "a.bin".into(),
                    size: 3,
                    sha256:
                        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                            .into(),
                }],
            },
        )
        .unwrap();
        assert_eq!(
            bytes,
            br#"{"files":[{"path":"a.bin","sha256":"sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","size":3}],"schema_version":1}"#
        );
    }

    #[test]
    fn canonical_json_recursively_sorts_object_keys() {
        let bytes = canonical_json_bytes(
            "test",
            &ObjectOrder {
                z: "last",
                a: "first",
            },
        )
        .expect("canonicalize");
        assert_eq!(bytes, br#"{"a":"first","z":"last"}"#);
    }

    #[test]
    fn the_digest_round_trips_pathological_f64_exactly() {
        const EXACT: f64 = 51.248178375505404;
        const EXACT_BITS: u64 = 0x4049_9fc4_4f1b_2f60;
        assert_eq!(EXACT.to_bits(), EXACT_BITS);
        let digest = |fabric: &FabricDef| fabric_def_identity(fabric).unwrap();

        let mut fabric = compatibility_fabric();
        fabric.connectors[0].length_m = Some(EXACT);
        let exact = digest(&fabric);

        let mut adjacent = fabric.clone();
        adjacent.connectors[0].length_m = Some(f64::from_bits(EXACT_BITS + 1));
        assert_ne!(exact, digest(&adjacent));

        let round_tripped: FabricDef =
            serde_json::from_slice(&serde_json::to_vec(&fabric).unwrap()).unwrap();
        assert_eq!(
            round_tripped.connectors[0].length_m.unwrap().to_bits(),
            EXACT_BITS
        );
        assert_eq!(digest(&round_tripped), exact);
    }

    #[test]
    fn the_digest_rejects_non_finite_floats() {
        let mut optional = compatibility_fabric();
        optional.pathways[0].max_fill_ratio = Some(f64::NAN);
        assert!(fabric_def_identity(&optional).is_err());
        let mut required = compatibility_fabric();
        required.racks[0].position_3d.as_mut().unwrap().x = f64::NAN;
        assert!(fabric_def_identity(&required).is_err());
    }

    struct RecordingReader<'a> {
        inner: Cursor<&'a [u8]>,
        max_requested: usize,
        read_calls: usize,
    }

    const GRAPH_ARTIFACT_READ_BUFFER_BYTES: usize = 64 * 1024;

    fn sha256_reader(reader: &mut impl Read) -> std::io::Result<(u64, String)> {
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        let mut buffer = [0u8; GRAPH_ARTIFACT_READ_BUFFER_BYTES];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            size = size.checked_add(read as u64).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "GraphIR artifact byte count exceeds u64",
                )
            })?;
            hasher.update(&buffer[..read]);
        }
        Ok((size, format!("sha256:{:x}", hasher.finalize())))
    }

    impl Read for RecordingReader<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.max_requested = self.max_requested.max(buffer.len());
            self.read_calls += 1;
            self.inner.read(buffer)
        }
    }

    #[test]
    fn graph_reader_uses_fixed_chunks_and_matches_byte_digest() {
        let bytes = vec![0x5a; GRAPH_ARTIFACT_READ_BUFFER_BYTES * 3 + 17];
        let mut reader = RecordingReader {
            inner: Cursor::new(bytes.as_slice()),
            max_requested: 0,
            read_calls: 0,
        };
        let (size, digest) = sha256_reader(&mut reader).expect("stream bytes");
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(digest, sha256_bytes(&bytes));
        assert_eq!(reader.max_requested, GRAPH_ARTIFACT_READ_BUFFER_BYTES);
        assert!(reader.read_calls >= 5, "three full chunks, a tail, and EOF");
    }

    struct FailingReader {
        returned_data: bool,
    }

    impl Read for FailingReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.returned_data {
                return Err(Error::other("injected read failure"));
            }
            self.returned_data = true;
            buffer[..3].copy_from_slice(b"abc");
            Ok(3)
        }
    }

    #[test]
    fn graph_reader_propagates_midstream_failure() {
        let error = sha256_reader(&mut FailingReader {
            returned_data: false,
        })
        .expect_err("read failure must fail closed");
        assert_eq!(error.kind(), ErrorKind::Other);
        assert!(error.to_string().contains("injected read failure"));
    }
}
