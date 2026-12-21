//! Validation boundary for development-contract machine-tool payloads.

use crate::{contract_json, contract_schema, contract_semantics};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The development query contract version every payload and export row follows.
pub const CONTRACT_VERSION: u32 = 1;

/// Logical base URI of the active development schema registry.
pub const CONTRACT_BASE: &str = "https://computwin.invalid/contracts/development/v1/";

pub(crate) mod private {
    pub trait Sealed {}
}

/// A generated payload type with its fixed, embedded schema URI.
///
/// This trait is sealed: a caller cannot bypass the chosen schema by supplying
/// an unrelated deserializable type.
pub trait Contract: private::Sealed + DeserializeOwned {
    /// Exact logical URI generated from the pinned schema registry.
    const SCHEMA: &'static str;
}

/// The boundary which rejected a payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Malformed, duplicate-key, non-finite or oversized JSON.
    Decode,
    /// A schema rule or generated shape rejects the value.
    Schema,
    /// Valid shape but inconsistent message fields.
    Semantic,
    /// The supplied request, limits or decoder options are invalid.
    Context,
}

impl Stage {
    /// Stable failure-layer name used by the independent fixture corpus.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decode => "decode",
            Self::Schema => "schema",
            Self::Semantic => "semantic",
            Self::Context => "context",
        }
    }
}

/// A bounded set of validation issues; no native query has run.
#[derive(Clone, Debug)]
pub struct ContractError {
    /// The first failing validation layer.
    pub stage: Stage,
    /// Up to sixteen issues; instance values are masked in schema errors.
    pub issues: Vec<String>,
}

impl std::fmt::Display for ContractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.stage.as_str(), self.issues.join("; "))
    }
}

impl std::error::Error for ContractError {}

impl ContractError {
    pub(crate) fn new(stage: Stage, message: impl Into<String>) -> Self {
        Self {
            stage,
            issues: vec![message.into()],
        }
    }
}

/// Optional request/limits evidence and bounds for a single JSON payload.
#[derive(Clone, Copy, Debug)]
pub struct DecodeOptions<'a> {
    /// Request corresponding to a tool response, checked before matching it.
    pub request: Option<&'a Value>,
    /// Validated operational limits used for page-size checks.
    pub limits: Option<&'a Value>,
    /// UTF-8 payload byte ceiling; defaults to 262,144.
    pub max_bytes: usize,
    /// Trusted policy for the configured byte allowance; syntax/schema stay strict.
    pub resource_policy: crate::resource_policy::ResourcePolicy,
    /// Container nesting ceiling; defaults to 128.
    pub max_depth: usize,
}

impl Default for DecodeOptions<'_> {
    fn default() -> Self {
        Self {
            request: None,
            limits: None,
            max_bytes: 262_144,
            resource_policy: crate::resource_policy::ResourcePolicy::Enforced,
            max_depth: 128,
        }
    }
}

/// Decode strict JSON, then validate its schema and cross-field invariants.
///
/// Unknown output fields are retained. Numeric rules use the raw decimal token;
/// ordinary floating values use serde_json's binary64 representation. Native entity
/// membership, source freshness and cursor authenticity require service checks.
pub fn decode_contract(
    reference: &str,
    raw: &str,
    options: DecodeOptions<'_>,
) -> Result<Value, ContractError> {
    let parsed = contract_json::parse(raw, options)?;
    contract_schema::validate(reference, &parsed)?;
    let value = parsed.value;
    let bounds = DecodeOptions {
        request: None,
        limits: None,
        ..options
    };
    let as_context = |mut error: ContractError| {
        error.stage = Stage::Context;
        error
    };
    let limits = options
        .limits
        .map(|limits| {
            validate_contract(
                &format!("{CONTRACT_BASE}common.schema.json#/$defs/Limits"),
                limits,
                bounds,
            )
        })
        .transpose()
        .map_err(as_context)?;
    let request = if let Some(request) = options.request {
        let file = reference.split('#').next().unwrap();
        let stem = file.strip_suffix(".response.schema.json").ok_or_else(|| {
            ContractError::new(
                Stage::Context,
                "Request context requires a tool response schema",
            )
        })?;
        Some(
            validate_contract(
                &format!("{stem}.request.schema.json"),
                request,
                DecodeOptions {
                    limits: limits.as_ref(),
                    ..bounds
                },
            )
            .map_err(as_context)?,
        )
    } else {
        None
    };
    let issues = contract_semantics::validate(
        &value,
        reference.strip_prefix(CONTRACT_BASE).unwrap(),
        request.as_ref(),
        limits.as_ref(),
        options.resource_policy,
    );
    if !issues.is_empty() {
        return Err(ContractError {
            stage: Stage::Semantic,
            issues,
        });
    }
    Ok(value)
}

/// Validate an already-parsed SDK value. Duplicate keys or precision discarded
/// by that SDK's parser cannot be recovered; prefer the raw JSON boundary.
pub fn validate_contract(
    reference: &str,
    value: &Value,
    options: DecodeOptions<'_>,
) -> Result<Value, ContractError> {
    let raw = contract_json::encode(value, options)?;
    decode_contract(reference, &raw, options)
}

/// Validate before converting into the schema's generated Rust representation.
///
/// ```
/// use fabric_dev_context::{contract::{decode_typed, DecodeOptions}, generated::RtCommonSafeCount};
/// let count = decode_typed::<RtCommonSafeCount>("1e2", DecodeOptions::default())?;
/// assert_eq!(count.0, 100);
/// # Ok::<(), fabric_dev_context::contract::ContractError>(())
/// ```
///
/// The return type must have a generated schema binding:
/// ```compile_fail
/// use fabric_dev_context::contract::{decode_typed, DecodeOptions};
/// let _ = decode_typed::<serde_json::Value>("{}", DecodeOptions::default());
/// ```
pub fn decode_typed<T: Contract>(
    raw: &str,
    options: DecodeOptions<'_>,
) -> Result<T, ContractError> {
    let mut value = decode_contract(T::SCHEMA, raw, options)?;
    contract_json::canonicalize_integers(&mut value);
    serde_json::from_value(value).map_err(|error| {
        ContractError::new(
            Stage::Schema,
            format!("Generated shape conversion failed: {error}"),
        )
    })
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn schema_base_names_the_contract_version() {
        assert!(CONTRACT_BASE.ends_with(&format!("/v{CONTRACT_VERSION}/")));
    }
}
