//! Authoritative, fail-closed codecs for CompuTwin product documents.
//!
//! Schema structs deliberately remain useful as in-memory data structures.
//! Product input must cross this boundary so unknown fields, duplicate YAML
//! keys, malformed values, and trailing input cannot disappear during Serde
//! deserialization.

use std::collections::HashSet;
use std::fmt;

use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

/// Human-readable identity carried into every codec failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentContext<'a> {
    pub kind: &'a str,
    pub version: &'a str,
}

impl<'a> DocumentContext<'a> {
    pub const fn new(kind: &'a str, version: &'a str) -> Self {
        Self { kind, version }
    }
}

/// A strict document decoding failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    context: String,
    path: Option<String>,
    message: String,
    unknown_field: bool,
}

impl DecodeError {
    pub fn new(
        context: DocumentContext<'_>,
        path: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            context: format!("{} document version {}", context.kind, context.version),
            path,
            message: message.into(),
            unknown_field: false,
        }
    }

    pub fn unknown(context: DocumentContext<'_>, path: String) -> Self {
        Self {
            context: format!("{} document version {}", context.kind, context.version),
            path: Some(path),
            message: "unknown field".to_owned(),
            unknown_field: true,
        }
    }

    /// Exact data path at which decoding failed, when the decoder reached a field.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// Whether the typed schema ignored an authored field.
    pub fn is_unknown_field(&self) -> bool {
        self.unknown_field
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.context)?;
        if let Some(path) = &self.path {
            write!(formatter, " at `{path}`")?;
        }
        write!(formatter, ": {}", self.message)
    }
}

impl std::error::Error for DecodeError {}

/// Decode one complete JSON value without permitting ignored fields.
///
/// Persisted trust companions use this function rather than maintaining a
/// second unknown-field/trailing-content implementation.
pub fn decode_json<T: DeserializeOwned>(
    bytes: &[u8],
    context: DocumentContext<'_>,
) -> Result<T, DecodeError> {
    let value = parse_json_value(bytes, context)?;
    decode_json_value(value, context)
}

/// Parse exactly one JSON value while rejecting duplicate mapping keys.
pub fn parse_json_value(
    bytes: &[u8],
    context: DocumentContext<'_>,
) -> Result<serde_json::Value, DecodeError> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = DuplicateRejectingJson::deserialize(&mut deserializer)
        .map_err(|error| DecodeError::new(context, None, error.to_string()))?
        .0;
    deserializer
        .end()
        .map_err(|error| DecodeError::new(context, None, error.to_string()))?;
    Ok(value)
}

/// `decode_json` without building the intermediate `Value` tree.
///
/// Returns `None` whenever `decode_json` might reject the bytes (a duplicate
/// key, an ignored field, a type error or trailing input); the caller then
/// runs `decode_json` for the exact error. A `Some` is a value `decode_json`
/// would return for the same bytes.
pub fn try_decode_json_streaming<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    DuplicateKeyCheck::deserialize(&mut deserializer).ok()?;
    deserializer.end().ok()?;
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let mut ignored = false;
    let value = serde_ignored::deserialize(&mut deserializer, |_| ignored = true).ok()?;
    deserializer.end().ok()?;
    (!ignored).then_some(value)
}

/// Decode a preflighted JSON value without permitting ignored fields.
pub fn decode_json_value<T: DeserializeOwned>(
    value: serde_json::Value,
    context: DocumentContext<'_>,
) -> Result<T, DecodeError> {
    decode_strict(&value, context)
}

/// `decode_json_value` over a borrowed JSON object, so a caller holding a map
/// (persisted producer metadata, RT-ARCH-764) decodes it strictly without
/// cloning it into a `Value`.
pub fn decode_json_object<T: DeserializeOwned>(
    object: &serde_json::Map<String, serde_json::Value>,
    context: DocumentContext<'_>,
) -> Result<T, DecodeError> {
    decode_strict(object, context)
}

/// Decode through serde_ignored, and on a typed failure decode again through
/// serde_path_to_error for the exact path. Both run over the same borrowed
/// deserializer.
fn decode_strict<'de, D, T>(deserializer: D, context: DocumentContext<'_>) -> Result<T, DecodeError>
where
    D: serde::Deserializer<'de> + Copy,
    T: Deserialize<'de>,
{
    let mut unknown = Vec::new();
    let decoded = serde_ignored::deserialize(deserializer, |path| {
        unknown.push(path.to_string());
    });

    match decoded {
        Ok(value) => {
            if let Some(path) = unknown.into_iter().next() {
                return Err(DecodeError::unknown(context, path));
            }
            Ok(value)
        }
        Err(_) => {
            let error = match serde_path_to_error::deserialize::<_, T>(deserializer) {
                Ok(_) => unreachable!("the same JSON value failed its first typed decode"),
                Err(error) => error,
            };
            let path = error.path().to_string();
            let path = (!path.is_empty() && path != ".").then_some(path);
            Err(DecodeError::new(context, path, error.inner().to_string()))
        }
    }
}

/// Where one component or port sits in a runtime fabric, rendered only for an error.
#[derive(Clone, Copy)]
enum IdentitySite {
    Group(usize),
    GroupSwitch(usize, usize),
    GroupCompute(usize, usize),
    Switch(usize),
    Compute(usize),
}

/// The port list of a component an identity belongs to.
#[derive(Clone, Copy)]
enum PortBank {
    Ports,
    NvlinkPorts,
}

/// One identity's location: a component, or one port of one of its banks.
#[derive(Clone, Copy)]
struct IdentityLocation {
    site: IdentitySite,
    port: Option<(PortBank, usize)>,
}

impl fmt::Display for IdentityLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.site {
            IdentitySite::Group(g) => write!(f, "groups[{g}]")?,
            IdentitySite::GroupSwitch(g, i) => write!(f, "groups[{g}].switches[{i}]")?,
            IdentitySite::GroupCompute(g, i) => write!(f, "groups[{g}].computes[{i}]")?,
            IdentitySite::Switch(i) => write!(f, "switches[{i}]")?,
            IdentitySite::Compute(i) => write!(f, "computes[{i}]")?,
        }
        match self.port {
            None => Ok(()),
            Some((PortBank::Ports, index)) => write!(f, ".ports[{index}]"),
            Some((PortBank::NvlinkPorts, index)) => write!(f, ".nvlink_ports[{index}]"),
        }
    }
}

/// Reject duplicate semantic identities in a decoded runtime fabric.
///
/// Identities are borrowed from the fabric and locations are rendered only when a
/// duplicate is reported, so a valid fabric costs no allocation per port.
pub fn validate_runtime_fabric_identities(
    fabric: &crate::FabricDef,
    context: DocumentContext<'_>,
) -> Result<(), DecodeError> {
    use std::borrow::Cow;

    fn duplicate(
        context: DocumentContext<'_>,
        path: String,
        identity: &str,
    ) -> Result<(), DecodeError> {
        Err(DecodeError::new(
            context,
            Some(path),
            format!("duplicate semantic identity {identity:?}"),
        ))
    }

    fn unique<'a>(
        context: DocumentContext<'_>,
        collection: &str,
        identities: impl IntoIterator<Item = Cow<'a, str>>,
    ) -> Result<(), DecodeError> {
        let mut seen: HashSet<Cow<'a, str>> = HashSet::new();
        for (index, identity) in identities.into_iter().enumerate() {
            if let Some(first) = seen.replace(identity) {
                return duplicate(context, format!("{collection}[{index}]"), &first);
            }
        }
        Ok(())
    }

    fn unique_at(
        context: DocumentContext<'_>,
        identities: &[(&str, IdentityLocation)],
    ) -> Result<(), DecodeError> {
        let mut seen = HashSet::with_capacity(identities.len());
        for (identity, location) in identities {
            if !seen.insert(*identity) {
                return duplicate(context, location.to_string(), identity);
            }
        }
        Ok(())
    }

    fn collect_ports<'a>(
        context: DocumentContext<'_>,
        site: IdentitySite,
        bank: PortBank,
        ports: &'a [crate::PortDef],
        port_paths: &mut Vec<(&'a str, IdentityLocation)>,
    ) -> Result<(), DecodeError> {
        let mut indexes = HashSet::with_capacity(ports.len());
        for (index, port) in ports.iter().enumerate() {
            if !indexes.insert(port.index) {
                let location = IdentityLocation {
                    site,
                    port: Some((bank, index)),
                };
                return duplicate(
                    context,
                    location.to_string(),
                    &format!("port index {}", port.index),
                );
            }
        }
        port_paths.extend(ports.iter().enumerate().map(|(index, port)| {
            (
                port.path.as_str(),
                IdentityLocation {
                    site,
                    port: Some((bank, index)),
                },
            )
        }));
        Ok(())
    }

    let located = |site| IdentityLocation { site, port: None };
    let mut components: Vec<(&str, IdentityLocation)> = Vec::new();
    let mut port_paths: Vec<(&str, IdentityLocation)> = Vec::new();
    for (index, group) in fabric.groups.iter().enumerate() {
        components.push((group.name.as_str(), located(IdentitySite::Group(index))));
        for (switch_index, switch) in group.switches.iter().enumerate() {
            let site = IdentitySite::GroupSwitch(index, switch_index);
            components.push((switch.path.as_str(), located(site)));
            collect_ports(
                context,
                site,
                PortBank::Ports,
                &switch.ports,
                &mut port_paths,
            )?;
        }
        for (compute_index, compute) in group.computes.iter().enumerate() {
            let site = IdentitySite::GroupCompute(index, compute_index);
            components.push((compute.path.as_str(), located(site)));
            collect_ports(
                context,
                site,
                PortBank::Ports,
                &compute.ports,
                &mut port_paths,
            )?;
            collect_ports(
                context,
                site,
                PortBank::NvlinkPorts,
                &compute.nvlink_ports,
                &mut port_paths,
            )?;
        }
    }
    for (index, switch) in fabric.switches.iter().enumerate() {
        let site = IdentitySite::Switch(index);
        components.push((switch.path.as_str(), located(site)));
        collect_ports(
            context,
            site,
            PortBank::Ports,
            &switch.ports,
            &mut port_paths,
        )?;
    }
    for (index, compute) in fabric.computes.iter().enumerate() {
        let site = IdentitySite::Compute(index);
        components.push((compute.path.as_str(), located(site)));
        collect_ports(
            context,
            site,
            PortBank::Ports,
            &compute.ports,
            &mut port_paths,
        )?;
        collect_ports(
            context,
            site,
            PortBank::NvlinkPorts,
            &compute.nvlink_ports,
            &mut port_paths,
        )?;
    }
    unique_at(context, &components)?;
    unique_at(context, &port_paths)?;
    unique(
        context,
        "connections",
        fabric
            .connections
            .iter()
            .map(|connection| Cow::Owned(connection.canonical_cable_identity())),
    )?;
    unique(
        context,
        "bundles",
        fabric
            .bundles
            .iter()
            .map(|item| Cow::Borrowed(item.name.as_str())),
    )?;
    unique(
        context,
        "connectors",
        fabric.connectors.iter().map(|item| match &item.id {
            crate::connector_id::ConnectorId::Opaque(text) => Cow::Borrowed(&**text),
            other => Cow::Owned(other.to_string()),
        }),
    )?;
    unique(
        context,
        "racks",
        fabric
            .racks
            .iter()
            .map(|item| Cow::Borrowed(item.id.as_str())),
    )?;
    unique(
        context,
        "panels",
        fabric
            .panels
            .iter()
            .map(|item| Cow::Borrowed(item.id.as_str())),
    )?;
    unique(
        context,
        "transceivers",
        fabric
            .transceivers
            .iter()
            .map(|item| Cow::Borrowed(item.id.as_str())),
    )?;
    unique(
        context,
        "graph_hierarchy",
        fabric
            .graph_hierarchy
            .iter()
            .map(|item| Cow::Borrowed(item.path.as_str())),
    )?;
    unique(
        context,
        "pathways",
        fabric
            .pathways
            .iter()
            .map(|item| Cow::Borrowed(item.stable_id())),
    )?;
    unique(
        context,
        "power_domains",
        fabric
            .power_domains
            .iter()
            .map(|item| Cow::Borrowed(item.id.as_str())),
    )?;
    unique(
        context,
        "route_policies",
        fabric
            .route_policies
            .iter()
            .map(|item| Cow::Borrowed(item.id.as_str())),
    )?;
    Ok(())
}

struct DuplicateRejectingJson(serde_json::Value);

impl<'de> Deserialize<'de> for DuplicateRejectingJson {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = DuplicateRejectingJson;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value without duplicate mapping keys")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(serde_json::Value::Bool(value)))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                serde_json::Number::from_f64(value)
                    .map(serde_json::Value::Number)
                    .map(DuplicateRejectingJson)
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(serde_json::Value::String(
                    value.to_owned(),
                )))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(serde_json::Value::String(value)))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(serde_json::Value::Null))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(DuplicateRejectingJson(serde_json::Value::Null))
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                DuplicateRejectingJson::deserialize(deserializer)
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<DuplicateRejectingJson>()? {
                    values.push(value.0);
                }
                Ok(DuplicateRejectingJson(serde_json::Value::Array(values)))
            }

            fn visit_map<A>(self, mut mapping: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut values = serde_json::Map::new();
                while let Some(key) = mapping.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate mapping key {key:?}"
                        )));
                    }
                    let value = mapping.next_value::<DuplicateRejectingJson>()?;
                    values.insert(key, value.0);
                }
                Ok(DuplicateRejectingJson(serde_json::Value::Object(values)))
            }
        }

        deserializer.deserialize_any(JsonVisitor)
    }
}

/// The duplicate-key rule of `DuplicateRejectingJson`, keeping only the keys
/// of the mapping being read rather than the whole tree.
// Slice-backed JSON keys can borrow directly from the input. Escaped keys use
// decoded owned strings so duplicate detection compares semantic key values.
struct PreflightKey<'a>(std::borrow::Cow<'a, str>);

impl<'de> Deserialize<'de> for PreflightKey<'de> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct KeyVisitor;
        impl<'de> Visitor<'de> for KeyVisitor {
            type Value = PreflightKey<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON mapping key")
            }

            fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
                Ok(PreflightKey(std::borrow::Cow::Borrowed(value)))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(PreflightKey(std::borrow::Cow::Owned(value.to_owned())))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(PreflightKey(std::borrow::Cow::Owned(value)))
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

struct DuplicateKeyCheck;

impl<'de> Deserialize<'de> for DuplicateKeyCheck {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct CheckVisitor;

        impl<'de> Visitor<'de> for CheckVisitor {
            type Value = DuplicateKeyCheck;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value without duplicate mapping keys")
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                if value.is_finite() {
                    Ok(DuplicateKeyCheck)
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(DuplicateKeyCheck)
            }

            fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                DuplicateKeyCheck::deserialize(deserializer)
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while sequence.next_element::<DuplicateKeyCheck>()?.is_some() {}
                Ok(DuplicateKeyCheck)
            }

            fn visit_map<A>(self, mut mapping: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut keys = HashSet::new();
                while let Some(key) = mapping.next_key::<PreflightKey<'_>>()? {
                    if !keys.insert(key.0) {
                        return Err(serde::de::Error::custom("duplicate mapping key"));
                    }
                    mapping.next_value::<DuplicateKeyCheck>()?;
                }
                Ok(DuplicateKeyCheck)
            }
        }

        deserializer.deserialize_any(CheckVisitor)
    }
}

/// Read a required JSON string discriminator without coercion.
pub fn required_json_string_field<'a>(
    value: &'a serde_json::Value,
    field: &str,
    context: DocumentContext<'_>,
) -> Result<&'a str, DecodeError> {
    let mapping = value.as_object().ok_or_else(|| {
        DecodeError::new(context, None, "top-level JSON document must be an object")
    })?;
    let value = mapping
        .get(field)
        .ok_or_else(|| DecodeError::new(context, Some(field.to_owned()), "missing field"))?;
    value.as_str().ok_or_else(|| {
        DecodeError::new(
            context,
            Some(field.to_owned()),
            format!("expected a string, got {value}"),
        )
    })
}

/// Read a required JSON `u32` version discriminator without coercion.
pub fn required_json_u32_field(
    value: &serde_json::Value,
    field: &str,
    context: DocumentContext<'_>,
) -> Result<u32, DecodeError> {
    let mapping = value.as_object().ok_or_else(|| {
        DecodeError::new(context, None, "top-level JSON document must be an object")
    })?;
    let value = mapping
        .get(field)
        .ok_or_else(|| DecodeError::new(context, Some(field.to_owned()), "missing field"))?;
    value
        .as_u64()
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| {
            DecodeError::new(
                context,
                Some(field.to_owned()),
                format!("expected an unsigned 32-bit integer, got {value}"),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cable_assembly::AssemblyTermination;
    use crate::FabricDef;
    use serde_json::{json, Value};

    const CONTEXT: DocumentContext<'static> = DocumentContext::new("system_model", "1");

    /// A default FabricDef plus every persisted wiring and obstacle-shape
    /// variant, so each internally tagged or untagged enum object is present.
    fn enum_bearing_fabric() -> Value {
        let mut fabric = serde_json::to_value(FabricDef::default()).unwrap();
        let panel = |id: &str, wiring: Value| {
            json!({
                "id": id, "rack_id": "rack", "positions": 2,
                "connector_type": "LcDuplex", "panel_type": "LC 1U",
                "label": null, "part": null, "modules": [], "accessories": [],
                "wiring": wiring,
            })
        };
        fabric["panels"] = json!([
            panel("shuffle", json!({"type": "shuffle", "mapping": [1, 0]})),
            panel(
                "lane_shuffle",
                json!({"type": "lane_shuffle", "lanes": 2, "mapping": [0, 2, 1, 3]}),
            ),
            panel("breakout", json!({"type": "breakout", "ratio": "1:2"})),
            panel(
                "schedule",
                json!({"type": "schedule", "format": crate::schema::PANEL_SCHEDULE_FORMAT,
                    "segments": [{"front_position": 0, "front_connector": "Mpo12",
                        "back_start": 0, "back_positions": 2, "back_connector": "LcDuplex"}]}),
            ),
            panel("named", json!("straight_through")),
        ]);
        let obstacle = |id: &str, shape: Value| json!({"id": id, "shape": shape});
        fabric["facility"] = json!({
            "units": "m",
            "obstacles": [
                obstacle("circle", json!({"type": "circle", "center": [0.0, 0.0], "radius_m": 1.0})),
                obstacle("rect", json!({"type": "rect", "min": [0.0, 0.0], "max": [1.0, 1.0]})),
                obstacle("polygon", json!({"type": "polygon", "points": [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]})),
                obstacle("box", json!({"type": "box", "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0]})),
            ],
        });
        decode_json_value::<FabricDef>(fabric.clone(), CONTEXT).expect("fixture decodes");
        fabric
    }

    fn with(mut value: Value, pointer: &str, key: &str, inserted: Value) -> Value {
        value
            .pointer_mut(pointer)
            .and_then(Value::as_object_mut)
            .unwrap_or_else(|| panic!("no object at {pointer}"))
            .insert(key.into(), inserted);
        value
    }

    /// RT-ARCH-764: serde buffers tagged and untagged enum content outside
    /// the serde_ignored wrapper, so only deny_unknown_fields on the enums
    /// rejects a key inside a variant.
    #[test]
    fn fabric_decode_rejects_unknown_keys_inside_tagged_and_untagged_enum_variants() {
        let fabric = enum_bearing_fabric();
        for (pointer, key) in [
            ("/panels/0/wiring", "back_connector"),
            ("/panels/1/wiring", "front_connector"),
            ("/panels/2/wiring", "extra"),
        ] {
            let error = decode_json_value::<FabricDef>(
                with(fabric.clone(), pointer, key, json!("x")),
                CONTEXT,
            )
            .expect_err(key);
            let path = error.path().unwrap_or_default().to_string();
            assert!(path.contains("wiring"), "{pointer}.{key}: {error}");
        }
        for (pointer, key) in [
            ("/facility/obstacles/0/shape", "radius_cm"),
            ("/facility/obstacles/0/shape", "keepout_m"),
            ("/facility/obstacles/1/shape", "z"),
            ("/facility/obstacles/2/shape", "z"),
            ("/facility/obstacles/3/shape", "z"),
        ] {
            let error = decode_json_value::<FabricDef>(
                with(fabric.clone(), pointer, key, json!(5)),
                CONTEXT,
            )
            .expect_err(key);
            assert!(error.to_string().contains(key), "{pointer}.{key}: {error}");
        }
    }

    /// RT-ARCH-764: serde drains every entry of an internally tagged unit
    /// variant, so the termination states with no payload are empty struct
    /// variants; they still serialize as `{"state": ...}`.
    #[test]
    fn assembly_termination_unit_states_reject_unknown_keys() {
        for value in [
            json!({"state": "unmated", "bind_port": "x"}),
            json!({"state": "unterminated", "x": 1}),
            json!({"state": "grouped", "x": 1}),
        ] {
            assert!(
                decode_json_value::<AssemblyTermination>(value.clone(), CONTEXT).is_err(),
                "accepted {value}"
            );
        }
        for value in [
            json!({"state": "unmated"}),
            json!({"state": "unterminated"}),
            json!({"state": "grouped"}),
        ] {
            let decoded = decode_json_value::<AssemblyTermination>(value.clone(), CONTEXT)
                .unwrap_or_else(|error| panic!("{value}: {error}"));
            assert_eq!(serde_json::to_value(decoded).unwrap(), value);
        }
    }

    fn object_pointers(value: &Value, pointer: String, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let escaped = key.replace('~', "~0").replace('/', "~1");
                    object_pointers(child, format!("{pointer}/{escaped}"), out);
                }
                out.push(pointer);
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    object_pointers(child, format!("{pointer}/{index}"), out);
                }
            }
            _ => {}
        }
    }

    /// RT-ARCH-764: inserting a fresh key into any object of a serialized
    /// FabricDef is either rejected or kept (map entries); it never vanishes.
    #[test]
    fn strict_fabric_decode_reports_or_keeps_every_inserted_key() {
        const KEY: &str = "zz_unknown_764";
        let fabric = enum_bearing_fabric();
        let mut pointers = Vec::new();
        object_pointers(&fabric, String::new(), &mut pointers);
        let mut dropped = Vec::new();
        for pointer in pointers {
            let changed = with(fabric.clone(), &pointer, KEY, json!(0));
            if let Ok(decoded) = decode_json_value::<FabricDef>(changed, CONTEXT) {
                let encoded = serde_json::to_value(decoded).unwrap();
                if encoded.pointer(&format!("{pointer}/{KEY}")).is_none() {
                    dropped.push(pointer);
                }
            }
        }
        assert!(
            dropped.is_empty(),
            "inserted key silently dropped at {dropped:?}"
        );
    }

    /// RT-ARCH-764: the borrowed object entry point reports exactly what the
    /// owned value entry point reports.
    #[test]
    fn decode_json_object_reports_the_same_unknown_path_as_decode_json_value() {
        let mut value = serde_json::to_value(FabricDef::default()).unwrap();
        value["facility"] = json!({"units": "m", "obstacles": [{"id": "o",
            "shape": {"type": "circle", "center": [0.0, 0.0], "radius_m": 1.0}}],
            "zz_unknown_764": 0});
        let Value::Object(map) = value.clone() else {
            unreachable!()
        };
        let borrowed = decode_json_object::<FabricDef>(&map, CONTEXT).unwrap_err();
        let owned = decode_json_value::<FabricDef>(value, CONTEXT).unwrap_err();
        assert!(borrowed.is_unknown_field() && owned.is_unknown_field());
        assert_eq!(borrowed.path(), owned.path());
        assert_eq!(borrowed, owned);
    }

    /// One serde-bearing item of a scanned source file.
    struct SourceItem {
        file: String,
        name: String,
        is_enum: bool,
        serde: String,
        /// Trimmed body lines at brace depth one (variants or fields).
        body: Vec<String>,
    }

    fn scan_items(
        file: &str,
        source: &str,
        items: &mut Vec<SourceItem>,
        flatten: &mut Vec<String>,
    ) {
        let lines: Vec<&str> = source.lines().collect();
        let mut serde = String::new();
        let mut index = 0;
        while index < lines.len() {
            let line = lines[index].trim();
            index += 1;
            if line.starts_with("//") || line.is_empty() {
                continue;
            }
            if line.starts_with("#[") {
                let mut attribute = line.to_string();
                let balance = |text: &str| {
                    text.matches('[').count() as i64 - text.matches(']').count() as i64
                };
                while balance(&attribute) > 0 && index < lines.len() {
                    attribute.push_str(lines[index].trim());
                    index += 1;
                }
                if attribute.starts_with("#[serde(") {
                    if attribute.contains("flatten") {
                        flatten.push(format!("{file}:{index}"));
                    }
                    serde.push_str(&attribute);
                }
                continue;
            }
            let declaration = line
                .trim_start_matches("pub(crate) ")
                .trim_start_matches("pub(super) ")
                .trim_start_matches("pub ");
            let kind = if declaration.starts_with("enum ") {
                Some(true)
            } else if declaration.starts_with("struct ") {
                Some(false)
            } else {
                None
            };
            if let Some(is_enum) = kind {
                let name: String = declaration
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                let mut body = Vec::new();
                let mut depth = line.matches('{').count() as i64 - line.matches('}').count() as i64;
                while depth > 0 && index < lines.len() {
                    let inner = lines[index].trim();
                    index += 1;
                    if depth == 1
                        && !inner.starts_with("//")
                        && !inner.starts_with("#[")
                        && !inner.starts_with('}')
                    {
                        body.push(
                            inner
                                .split(" //")
                                .next()
                                .unwrap_or(inner)
                                .trim()
                                .to_string(),
                        );
                    }
                    depth += inner.matches('{').count() as i64 - inner.matches('}').count() as i64;
                }
                items.push(SourceItem {
                    file: file.to_string(),
                    name,
                    is_enum,
                    serde: std::mem::take(&mut serde),
                    body,
                });
                continue;
            }
            serde.clear();
        }
    }

    fn rust_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    fn is_unit_variant(line: &str) -> bool {
        let name = line.trim_end_matches(',');
        !name.is_empty()
            && line.ends_with(',')
            && name.chars().next().is_some_and(char::is_uppercase)
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    }

    /// RT-ARCH-764 guard: serde buffers internally tagged and untagged enum
    /// content outside the strict codec's serde_ignored wrapper, so unknown
    /// keys there are rejected only by `deny_unknown_fields` on the enum, on
    /// newtype payload types, and by never using internally tagged unit
    /// variants (serde drains their keys). `flatten` would hide keys the
    /// same way.
    #[test]
    fn persisted_serde_enums_deny_unknown_fields_and_avoid_unit_tagged_variants() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut items = Vec::new();
        let mut flatten = Vec::new();
        for crate_name in [
            "fabric-model",
            "fabric-design",
            "fabric-engine",
            "fabric-verilog",
            "fabric-trust",
        ] {
            let mut files = Vec::new();
            rust_sources(&root.join("..").join(crate_name).join("src"), &mut files);
            assert!(!files.is_empty(), "{crate_name} has no sources");
            for file in files {
                let source = std::fs::read_to_string(&file).unwrap();
                let label = format!(
                    "{crate_name}/{}",
                    file.file_name().unwrap().to_string_lossy()
                );
                let mut found = Vec::new();
                scan_items(&label, &source, &mut items, &mut found);
                // fabric-trust is exempt from the flatten rule only: its
                // canonical_json test struct is Serialize-only.
                if crate_name != "fabric-trust" {
                    flatten.extend(found);
                }
            }
        }
        let mut offenders = Vec::new();
        let strict = |name: &str| {
            let definitions: Vec<_> = items.iter().filter(|item| item.name == name).collect();
            definitions.iter().all(|item| {
                item.serde.contains("deny_unknown_fields")
                    || (item.is_enum && item.body.iter().all(|line| is_unit_variant(line)))
            })
        };
        let defined = |name: &str| items.iter().any(|item| item.name == name);
        for item in items.iter().filter(|item| item.is_enum) {
            let tagged = item.serde.contains("tag =");
            let untagged = item.serde.contains("untagged");
            if !(tagged || untagged) {
                continue;
            }
            if !item.serde.contains("deny_unknown_fields") {
                offenders.push(format!(
                    "{} {}: no deny_unknown_fields",
                    item.file, item.name
                ));
            }
            if tagged {
                for line in item.body.iter().filter(|line| is_unit_variant(line)) {
                    offenders.push(format!(
                        "{} {}: internally tagged unit variant {line} (use an empty struct variant)",
                        item.file, item.name
                    ));
                }
            }
            if untagged {
                for line in &item.body {
                    let Some(open) = line.find('(') else { continue };
                    if !line.ends_with("),") || !line[..open].chars().all(|c| c.is_alphanumeric()) {
                        continue;
                    }
                    let payload = &line[open + 1..line.len() - 2];
                    let ty = payload
                        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .filter(|part| part.chars().next().is_some_and(char::is_uppercase))
                        .last()
                        .unwrap_or_default();
                    if defined(ty) && !strict(ty) {
                        offenders.push(format!(
                            "{} {}: newtype payload {ty} has no deny_unknown_fields",
                            item.file, item.name
                        ));
                    }
                }
            }
        }
        for site in flatten {
            offenders.push(format!("{site}: #[serde(flatten)] hides unknown keys"));
        }
        assert!(
            items
                .iter()
                .filter(|item| item.serde.contains("tag ="))
                .count()
                >= 5,
            "the scan must see the persisted tagged enums"
        );
        assert!(
            offenders.is_empty(),
            "serde strictness offenders:\n{}",
            offenders.join("\n")
        );
    }
}

#[cfg(test)]
mod identity_allocations {
    use super::*;

    /// A fabric of `switches` switches with `ports` ports each.
    fn fabric(switches: usize, ports: u32) -> crate::FabricDef {
        let mut fabric = crate::FabricDef::new("t");
        for switch in 0..switches {
            fabric.switches.push(crate::SwitchDef {
                name: format!("sw{switch}"),
                path: format!("dc.sw{switch}"),
                ports: (0..ports)
                    .map(|index| crate::PortDef {
                        index,
                        path: format!("dc.sw{switch}.p{index}"),
                        direction: Default::default(),
                    })
                    .collect(),
                ..Default::default()
            });
        }
        fabric
    }

    /// RT-ARCH-760: checking identities allocates per component and collection, not per port.
    #[test]
    fn port_identities_are_checked_without_allocating_per_port() {
        use crate::alloc_count::allocations_during;
        let context = DocumentContext::new("fabric", "1");
        let small = fabric(10, 8);
        let large = fabric(10, 64);
        validate_runtime_fabric_identities(&small, context).unwrap();
        let (result, few) =
            allocations_during(|| validate_runtime_fabric_identities(&small, context));
        result.unwrap();
        let (result, many) =
            allocations_during(|| validate_runtime_fabric_identities(&large, context));
        result.unwrap();
        // Eight times the ports must not cost eight times the allocations: hash set growth
        // is the only thing that scales with the number of ports.
        let per_port = (many - few) as f64 / (10.0 * (64.0 - 8.0));
        assert!(
            per_port < 0.1,
            "{per_port} allocations per port ({few} for 80 ports, {many} for 640)"
        );
        // Duplicates are still reported with their location.
        let mut duplicate = small.clone();
        duplicate.switches[3].ports[5].path = duplicate.switches[2].ports[1].path.clone();
        let error = validate_runtime_fabric_identities(&duplicate, context).unwrap_err();
        assert!(
            error.to_string().contains("switches[3].ports[5]"),
            "{error}"
        );
        let mut index = small.clone();
        index.switches[4].ports[6].index = 2;
        let error = validate_runtime_fabric_identities(&index, context).unwrap_err();
        assert!(
            error.to_string().contains("switches[4].ports[6]")
                && error.to_string().contains("port index 2"),
            "{error}"
        );
        let mut clash = small.clone();
        clash.switches[9].path = "dc.sw0".into();
        let error = validate_runtime_fabric_identities(&clash, context).unwrap_err();
        assert!(error.to_string().contains("switches[9]"), "{error}");
    }
}
