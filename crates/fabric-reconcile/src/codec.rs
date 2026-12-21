//! Strict, versioned document codecs for reconciliation-owned persistence.
//!
//! Every persisted document is an envelope `{kind, version, payload}`. Decoding
//! requires the exact `kind` and the one accepted `version` (always 1), rejects
//! unknown fields at any depth, and requires the bytes to equal the canonical
//! encoding of the decoded value. Canonical bytes therefore have one spelling,
//! and their SHA-256 digest is a kind-bound content identity.
//!
//! Decoding never inspects filenames, timestamps or the presence of payload
//! fields. A missing envelope is rejected.

use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use thiserror::Error;

use crate::ObservedTopology;

/// Serialization syntax of a document family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentFormat {
    /// Compact canonical JSON followed by one newline.
    Json,
}

impl fmt::Display for DocumentFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Json => "JSON",
        })
    }
}

/// Typed decode/encode failures shared by every strict document family.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DocumentError {
    #[error("{kind} document is not valid {format}: {reason}")]
    Syntax {
        kind: &'static str,
        format: DocumentFormat,
        reason: String,
    },
    #[error("{kind} document has no `kind`/`version` envelope")]
    MissingEnvelope { kind: &'static str },
    #[error("unsupported document format: found {found}, accepted {expected}")]
    WrongKind {
        expected: &'static str,
        found: String,
    },
    #[error("{kind} document has a missing or non-integer `version`")]
    MissingVersion { kind: &'static str },
    #[error(
        "unsupported {kind} document format: found version {found}, accepted version {accepted}"
    )]
    UnsupportedVersion {
        kind: &'static str,
        found: u64,
        accepted: u32,
    },
    #[error("{kind} document version {version}: unknown field `{path}`")]
    UnknownField {
        kind: &'static str,
        version: u32,
        path: String,
    },
    #[error("{kind} document version {version} is invalid: {reason}")]
    Invalid {
        kind: &'static str,
        version: u32,
        reason: String,
    },
    #[error("{kind} document version {version} is not in canonical form")]
    NonCanonical { kind: &'static str, version: u32 },
    #[error("{kind} digest mismatch: expected {expected}, found {found}")]
    DigestMismatch {
        kind: &'static str,
        expected: String,
        found: String,
    },
}

/// A `sha256:<64 lowercase hex>` content digest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sha256Digest(String);

impl Sha256Digest {
    pub const PREFIX: &'static str = "sha256:";

    /// Digest of exact bytes.
    pub fn of(bytes: &[u8]) -> Self {
        let digest = Sha256::digest(bytes);
        let mut text = String::with_capacity(Self::PREFIX.len() + 64);
        text.push_str(Self::PREFIX);
        for byte in digest {
            text.push_str(&format!("{byte:02x}"));
        }
        Self(text)
    }

    /// Accept a bare 64-character lowercase hex SHA-256 value.
    pub fn from_hex(hex: &str) -> Result<Self, String> {
        Self::try_from(format!("{}{hex}", Self::PREFIX))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Sha256Digest {
    type Error = String;
    fn try_from(value: String) -> Result<Self, String> {
        let hex = value
            .strip_prefix(Self::PREFIX)
            .ok_or_else(|| format!("digest `{value}` must start with `sha256:`"))?;
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(format!(
                "digest `{value}` must carry 64 lowercase hexadecimal digits"
            ));
        }
        Ok(Self(value))
    }
}

impl From<Sha256Digest> for String {
    fn from(value: Sha256Digest) -> Self {
        value.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Canonical compact JSON bytes of a plain serde value (no envelope).
pub fn canonical_json(value: &impl Serialize) -> Result<Vec<u8>, String> {
    serde_json::to_vec(value).map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct EnvelopeOut<'a, T> {
    kind: &'a str,
    version: u32,
    payload: &'a T,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeIn<T> {
    #[allow(dead_code)]
    kind: String,
    #[allow(dead_code)]
    version: u32,
    payload: T,
}

/// Encode a payload in its canonical envelope.
pub fn encode_document<T: Serialize>(
    format: DocumentFormat,
    kind: &'static str,
    version: u32,
    payload: &T,
) -> Result<Vec<u8>, DocumentError> {
    let envelope = EnvelopeOut {
        kind,
        version,
        payload,
    };
    let invalid = |reason: String| DocumentError::Invalid {
        kind,
        version,
        reason,
    };
    match format {
        DocumentFormat::Json => {
            let mut bytes = serde_json::to_vec(&envelope).map_err(|e| invalid(e.to_string()))?;
            bytes.push(b'\n');
            Ok(bytes)
        }
    }
}

fn parse_value(
    bytes: &[u8],
    format: DocumentFormat,
    kind: &'static str,
) -> Result<serde_json::Value, DocumentError> {
    let syntax = |reason: String| DocumentError::Syntax {
        kind,
        format,
        reason,
    };
    match format {
        DocumentFormat::Json => serde_json::from_slice(bytes).map_err(|e| syntax(e.to_string())),
    }
}

/// Check the exact envelope header: the one accepted `kind` and `version`.
fn check_envelope(
    bytes: &[u8],
    format: DocumentFormat,
    kind: &'static str,
    accepted: u32,
) -> Result<(), DocumentError> {
    let value = parse_value(bytes, format, kind)?;
    let object = value
        .as_object()
        .ok_or(DocumentError::MissingEnvelope { kind })?;
    let found = match object.get("kind") {
        Some(serde_json::Value::String(found)) => found,
        Some(other) => {
            return Err(DocumentError::WrongKind {
                expected: kind,
                found: other.to_string(),
            })
        }
        None => return Err(DocumentError::MissingEnvelope { kind }),
    };
    if found != kind {
        return Err(DocumentError::WrongKind {
            expected: kind,
            found: found.clone(),
        });
    }
    let version = object
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(DocumentError::MissingVersion { kind })?;
    if version == u64::from(accepted) {
        Ok(())
    } else {
        Err(DocumentError::UnsupportedVersion {
            kind,
            found: version,
            accepted,
        })
    }
}

/// First path present in `input` but absent from the canonical re-encoding.
fn unknown_path(input: &serde_json::Value, canonical: &serde_json::Value) -> Option<String> {
    fn walk(
        input: &serde_json::Value,
        canonical: &serde_json::Value,
        path: &mut String,
    ) -> Option<String> {
        match (input, canonical) {
            (serde_json::Value::Object(input), serde_json::Value::Object(canonical)) => {
                for (key, value) in input {
                    let len = path.len();
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(key);
                    let found = match canonical.get(key) {
                        None => Some(path.clone()),
                        Some(other) => walk(value, other, path),
                    };
                    if found.is_some() {
                        return found;
                    }
                    path.truncate(len);
                }
                None
            }
            (serde_json::Value::Array(input), serde_json::Value::Array(canonical)) => {
                for (index, (value, other)) in input.iter().zip(canonical).enumerate() {
                    let len = path.len();
                    path.push_str(&format!("[{index}]"));
                    if let Some(found) = walk(value, other, path) {
                        return Some(found);
                    }
                    path.truncate(len);
                }
                None
            }
            _ => None,
        }
    }
    walk(input, canonical, &mut String::new())
}

/// Decode a document of the one accepted `kind` and `version`; any other kind
/// or version is rejected.
pub fn decode_document<T: Serialize + DeserializeOwned>(
    bytes: &[u8],
    format: DocumentFormat,
    kind: &'static str,
    version: u32,
) -> Result<T, DocumentError> {
    check_envelope(bytes, format, kind, version)?;
    let input = parse_value(bytes, format, kind)?;
    let invalid = |reason: String| DocumentError::Invalid {
        kind,
        version,
        reason,
    };
    // Decode from the original bytes so duplicate keys are typed errors.
    let envelope: EnvelopeIn<T> = match format {
        DocumentFormat::Json => serde_json::from_slice(bytes).map_err(|e| e.to_string()),
    }
    .map_err(|reason| {
        if let Some(field) = reason
            .find("unknown field `")
            .and_then(|at| reason[at + "unknown field `".len()..].split('`').next())
        {
            DocumentError::UnknownField {
                kind,
                version,
                path: field.to_string(),
            }
        } else {
            invalid(reason)
        }
    })?;
    let canonical = encode_document(format, kind, version, &envelope.payload)?;
    let reparsed = parse_value(&canonical, format, kind)?;
    if let Some(path) = unknown_path(&input, &reparsed) {
        return Err(DocumentError::UnknownField {
            kind,
            version,
            path,
        });
    }
    if canonical != bytes {
        return Err(DocumentError::NonCanonical { kind, version });
    }
    Ok(envelope.payload)
}

// ─── Observed snapshots ──────────────────────────────────────────

/// Kind of the observed-snapshot document.
pub const OBSERVED_SNAPSHOT_KIND: &str = "computwin.observed-snapshot";
/// The one accepted observed-snapshot version.
pub const OBSERVED_SNAPSHOT_VERSION: u32 = 1;

fn validate_observed(observed: &ObservedTopology) -> Result<(), String> {
    for device in &observed.devices {
        if !device.evidence.confidence.is_finite() {
            return Err(format!(
                "device `{}` evidence confidence must be finite",
                device.path
            ));
        }
    }
    for link in &observed.links {
        if !link.evidence.confidence.is_finite() {
            return Err(format!(
                "link {} -> {} evidence confidence must be finite",
                link.src_port, link.dst_port
            ));
        }
        if link.length_m.is_some_and(|length| !length.is_finite()) {
            return Err(format!(
                "link {} -> {} length must be finite",
                link.src_port, link.dst_port
            ));
        }
    }
    Ok(())
}

/// Canonical bytes of an observed snapshot document.
pub fn encode_observed_snapshot(observed: &ObservedTopology) -> Result<Vec<u8>, DocumentError> {
    validate_observed(observed).map_err(|reason| DocumentError::Invalid {
        kind: OBSERVED_SNAPSHOT_KIND,
        version: OBSERVED_SNAPSHOT_VERSION,
        reason,
    })?;
    encode_document(
        DocumentFormat::Json,
        OBSERVED_SNAPSHOT_KIND,
        OBSERVED_SNAPSHOT_VERSION,
        observed,
    )
}

/// Strictly decode an observed snapshot document.
pub fn decode_observed_snapshot(bytes: &[u8]) -> Result<ObservedTopology, DocumentError> {
    let observed: ObservedTopology = decode_document(
        bytes,
        DocumentFormat::Json,
        OBSERVED_SNAPSHOT_KIND,
        OBSERVED_SNAPSHOT_VERSION,
    )?;
    validate_observed(&observed).map_err(|reason| DocumentError::Invalid {
        kind: OBSERVED_SNAPSHOT_KIND,
        version: OBSERVED_SNAPSHOT_VERSION,
        reason,
    })?;
    Ok(observed)
}

/// Kind-bound identity of an observed snapshot: digest of its canonical document.
pub fn observed_snapshot_digest(
    observed: &ObservedTopology,
) -> Result<Sha256Digest, DocumentError> {
    Ok(Sha256Digest::of(&encode_observed_snapshot(observed)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Evidence, EvidenceKind, ObservedDevice, ObservedDeviceType, ObservedLink};
    use chrono::TimeZone;

    pub(crate) fn sample_observed() -> ObservedTopology {
        let evidence = Evidence {
            source: "cutsheet:row1".into(),
            kind: EvidenceKind::Import,
            last_seen: chrono::Utc.with_ymd_and_hms(2026, 10, 1, 12, 0, 0).unwrap(),
            confidence: 1.0,
        };
        ObservedTopology {
            name: "observed".into(),
            gathered_at: chrono::Utc.with_ymd_and_hms(2026, 10, 1, 12, 0, 0).unwrap(),
            devices: vec![ObservedDevice {
                path: "dc/sw0".into(),
                device_type: ObservedDeviceType::Switch,
                tier: Some("leaf".into()),
                evidence: evidence.clone(),
                ports_seen: vec!["dc/sw0/p0".into()],
            }],
            links: vec![ObservedLink {
                src_device: "dc/sw0".into(),
                src_port: "dc/sw0/p0".into(),
                dst_device: "dc/n0".into(),
                dst_port: "dc/n0/nic0".into(),
                cable_id: Some("CAB-1".into()),
                connector_type: Some("LC".into()),
                medium: None,
                length_m: Some(3.0),
                evidence,
            }],
        }
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn observed_round_trip_is_canonical_and_digest_is_stable() {
        let bytes = encode_observed_snapshot(&sample_observed()).unwrap();
        assert!(text(&bytes).starts_with(&format!(
            "{{\"kind\":\"{OBSERVED_SNAPSHOT_KIND}\",\"version\":1,\"payload\":{{"
        )));
        let decoded = decode_observed_snapshot(&bytes).unwrap();
        assert_eq!(encode_observed_snapshot(&decoded).unwrap(), bytes);
        // Golden vector of the document kind and payload.
        assert_eq!(
            observed_snapshot_digest(&sample_observed())
                .unwrap()
                .as_str(),
            OBSERVED_GOLDEN_DIGEST
        );
    }

    const OBSERVED_GOLDEN_DIGEST: &str =
        "sha256:63dde379939ccd110c018c7b247616275be5b59e0072f9bbd82bace9a8c3407d";

    #[test]
    fn observed_snapshot_v1_is_read_and_any_other_kind_or_version_is_rejected() {
        assert_eq!(OBSERVED_SNAPSHOT_KIND, "computwin.observed-snapshot");
        assert_eq!(OBSERVED_SNAPSHOT_VERSION, 1);
        let current = text(&encode_observed_snapshot(&sample_observed()).unwrap());
        assert!(current.contains("\"kind\":\"computwin.observed-snapshot\",\"version\":1"));
        assert_eq!(
            decode_observed_snapshot(current.as_bytes()).unwrap().name,
            "observed"
        );
        for other in [
            "computwin.observed-snapshot.v2",
            "racktwin.observed-snapshot",
            "",
        ] {
            let tampered = current.replace(OBSERVED_SNAPSHOT_KIND, other);
            assert_eq!(
                decode_observed_snapshot(tampered.as_bytes())
                    .unwrap_err()
                    .to_string(),
                format!(
                    "unsupported document format: found {other}, accepted {OBSERVED_SNAPSHOT_KIND}"
                )
            );
        }
        for other in [0, 2, 99] {
            let tampered = current.replace("\"version\":1", &format!("\"version\":{other}"));
            assert_eq!(
                decode_observed_snapshot(tampered.as_bytes())
                    .unwrap_err()
                    .to_string(),
                format!(
                    "unsupported {OBSERVED_SNAPSHOT_KIND} document format: found version {other}, \
                     accepted version 1"
                )
            );
        }
    }

    #[test]
    fn observed_rejects_a_bare_value_without_an_envelope() {
        let bare = serde_json::to_vec(&sample_observed()).unwrap();
        assert_eq!(
            decode_observed_snapshot(&bare).unwrap_err(),
            DocumentError::MissingEnvelope {
                kind: OBSERVED_SNAPSHOT_KIND
            }
        );
    }

    #[test]
    fn observed_rejects_wrong_kind_and_missing_version() {
        let bytes = text(&encode_observed_snapshot(&sample_observed()).unwrap());
        let wrong = bytes.replace(OBSERVED_SNAPSHOT_KIND, "racktwin.reconcile-plan");
        assert!(matches!(
            decode_observed_snapshot(wrong.as_bytes()).unwrap_err(),
            DocumentError::WrongKind { .. }
        ));
        let missing = bytes.replace("\"version\":1,", "");
        assert_eq!(
            decode_observed_snapshot(missing.as_bytes()).unwrap_err(),
            DocumentError::MissingVersion {
                kind: OBSERVED_SNAPSHOT_KIND
            }
        );
        let string_version = bytes.replace("\"version\":1", "\"version\":\"1\"");
        assert_eq!(
            decode_observed_snapshot(string_version.as_bytes()).unwrap_err(),
            DocumentError::MissingVersion {
                kind: OBSERVED_SNAPSHOT_KIND
            }
        );
    }

    #[test]
    fn observed_rejects_unknown_fields_at_every_depth() {
        let bytes = text(&encode_observed_snapshot(&sample_observed()).unwrap());
        for (from, to, path) in [
            ("{\"kind\"", "{\"extra\":1,\"kind\"", "extra"),
            (
                "\"payload\":{",
                "\"payload\":{\"extra\":1,",
                "payload.extra",
            ),
            (
                "\"src_device\"",
                "\"extra\":true,\"src_device\"",
                "payload.links[0].extra",
            ),
            (
                "\"confidence\":1.0}",
                "\"confidence\":1.0,\"extra\":0}",
                "payload.devices[0].evidence.extra",
            ),
        ] {
            let tampered = bytes.replacen(from, to, 1);
            assert_ne!(tampered, bytes);
            match decode_observed_snapshot(tampered.as_bytes()).unwrap_err() {
                DocumentError::UnknownField { path: found, .. } => {
                    assert_eq!(found, path, "{tampered}")
                }
                other => panic!("expected unknown field {path}, got {other:?}"),
            }
        }
    }

    #[test]
    fn observed_rejects_duplicate_keys_and_noncanonical_spelling() {
        let bytes = text(&encode_observed_snapshot(&sample_observed()).unwrap());
        let duplicate = bytes.replacen(
            "\"name\":\"observed\"",
            "\"name\":\"observed\",\"name\":\"other\"",
            1,
        );
        assert!(matches!(
            decode_observed_snapshot(duplicate.as_bytes()).unwrap_err(),
            DocumentError::Invalid { reason, .. } if reason.contains("duplicate field")
        ));
        let spaced = bytes.replacen("\"version\":1", "\"version\": 1", 1);
        assert_eq!(
            decode_observed_snapshot(spaced.as_bytes()).unwrap_err(),
            DocumentError::NonCanonical {
                kind: OBSERVED_SNAPSHOT_KIND,
                version: 1
            }
        );
        let malformed = &bytes[..bytes.len() / 2];
        assert!(matches!(
            decode_observed_snapshot(malformed.as_bytes()).unwrap_err(),
            DocumentError::Syntax { .. }
        ));
    }

    #[test]
    fn observed_rejects_non_finite_values() {
        let mut observed = sample_observed();
        observed.links[0].length_m = Some(f64::NAN);
        assert!(matches!(
            encode_observed_snapshot(&observed).unwrap_err(),
            DocumentError::Invalid { .. }
        ));
    }

    #[test]
    fn digest_rejects_non_canonical_spellings() {
        assert!(Sha256Digest::try_from("sha256:ABC".to_string()).is_err());
        assert!(Sha256Digest::try_from(format!("sha256:{}", "A".repeat(64))).is_err());
        assert!(Sha256Digest::try_from(format!("md5:{}", "a".repeat(64))).is_err());
        assert!(Sha256Digest::try_from(format!("sha256:{}", "a".repeat(64))).is_ok());
    }
}
