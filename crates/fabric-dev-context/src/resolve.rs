//! Native snapshot resolution with explicit inputs and build provenance.

use crate::resource_policy::ResourcePolicy;
use crate::{
    generated::{
        RtCommonEngineIdentity, RtCommonSha256, RtCommonSource, RtDependency,
        RtDependencyVariant0RolesItem,
    },
    input::{CaptureLimits, InputCapture, InputError, InputErrorKind, InputRole},
    native::{read_native, term_seal, ModelKind, NativeLoadError},
    service::Cancellation,
    snapshot::MachineSnapshot,
};
use fabric_model::{materialized::LengthMethod, MaterializeDefaults};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(crate) const MATERIALIZATION: MaterializeDefaults = MaterializeDefaults {
    length_method: LengthMethod::Euclidean,
    slack_pct: 0.0,
    units: "m",
    skip_strands: false,
    skip_bom: false,
    skip_connectors: false,
};

/// Trusted worker configuration. Resource/process ownership remains with R06.
pub struct ResolveOptions {
    /// Explicit allowed directories; their canonical identities are fixed before retry.
    pub roots: Vec<PathBuf>,
    /// Captured byte and dependency-record ceilings per attempt.
    pub capture_limits: CaptureLimits,
    /// Actual native executable identity supplied by its build integration.
    pub engine: RtCommonEngineIdentity,
}

/// Failure without a published snapshot or substitute model.
#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    /// Native codec, input, capability or solver failure, retaining its category.
    #[error(transparent)]
    Native(#[from] NativeLoadError),
    /// Invalid trusted configuration or unrepresentable provenance.
    #[error("invalid resolution configuration: {0}")]
    InvalidArgument(String),
    /// Native materialization/identity failure; no filtered partial result.
    #[error("native materialization failed: {0}")]
    Materialization(String),
}

impl From<InputError> for ResolveError {
    fn from(error: InputError) -> Self {
        Self::Native(NativeLoadError::Input(error))
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub(crate) fn json_digest(value: &Value) -> String {
    // serde_json's map is ordered in this workspace. Explicitly sort recursively
    // as well so enabling preserve_order in another consumer cannot change identity.
    let mut value = value.clone();
    value.sort_all_objects();
    digest(&serde_json::to_vec(&value).expect("JSON value is serializable"))
}

fn options_value() -> Result<Value, ResolveError> {
    Ok(json!({
        "materialization": {
            "length_method": match MATERIALIZATION.length_method {
                LengthMethod::Euclidean => "euclidean", LengthMethod::Manhattan => "manhattan"
            },
            "slack_pct": MATERIALIZATION.slack_pct, "units": MATERIALIZATION.units,
            "skip_strands": MATERIALIZATION.skip_strands, "skip_bom": MATERIALIZATION.skip_bom,
            "skip_connectors": MATERIALIZATION.skip_connectors
        }
    }))
}

fn provenance(inputs: &InputCapture) -> Result<RtCommonSource, ResolveError> {
    // The only admitted native input is a sealed system model.
    let (kind, version) = ("system_model", "1");
    let entries: Vec<_> = inputs
        .dependencies()
        .into_iter()
        .filter_map(|record| match record {
            RtDependency::Variant0 {
                roles, uri, sha256, ..
            } if roles.contains(&RtDependencyVariant0RolesItem::Entry) => Some((uri, sha256)),
            _ => None,
        })
        .collect();
    let [(uri, sha256)] = entries.as_slice() else {
        return Err(ResolveError::InvalidArgument(
            "resolution must capture exactly one entry".into(),
        ));
    };
    serde_json::from_value(json!({"uri":uri,"sha256":sha256,"kind":kind,"version":version}))
        .map_err(|error| ResolveError::InvalidArgument(error.to_string()))
}

/// Open a verified normalized machine and retain its query session.
pub fn resolve_machine(
    source: &Path,
    expected_source_sha256: Option<&RtCommonSha256>,
    options: &ResolveOptions,
    cancel: Cancellation,
) -> anyhow::Result<crate::term_session::TermSession> {
    resolve_machine_with_resource_policy(
        source,
        expected_source_sha256,
        options,
        ResourcePolicy::Enforced,
        cancel,
    )
}

pub fn resolve_machine_with_resource_policy(
    source: &Path,
    expected_source_sha256: Option<&RtCommonSha256>,
    options: &ResolveOptions,
    resource_policy: ResourcePolicy,
    cancel: Cancellation,
) -> anyhow::Result<crate::term_session::TermSession> {
    let snapshot = capture_machine(
        source,
        expected_source_sha256,
        options,
        resource_policy,
        cancel,
    )?;
    crate::term_session::TermSession::from_snapshot(source, snapshot)
}

fn fingerprint(
    inputs: &InputCapture,
    options: &ResolveOptions,
    builtin_catalog_sha256: &str,
    semantic_options: &Value,
) -> String {
    json_digest(&json!({
        "snapshot_format": 2, "input_digest": inputs.input_digest(),
        "engine": {"version": options.engine.version,"build_id":options.engine.build_id},
        "builtin_catalog_sha256": builtin_catalog_sha256, "semantic_options": semantic_options
    }))
}

/// Captured inputs and fingerprint for opening a normalized machine. The session verifies
/// the database rows and authority evidence when it opens the capture.
pub struct MachineCapture(pub(crate) MachineSnapshot);

impl MachineCapture {
    pub fn fingerprint(&self) -> &str {
        self.0.fingerprint()
    }

    pub fn snapshot(&self) -> &MachineSnapshot {
        &self.0
    }
}

pub fn capture_machine(
    source: &Path,
    expected_source_sha256: Option<&RtCommonSha256>,
    options: &ResolveOptions,
    resource_policy: ResourcePolicy,
    cancel: Cancellation,
) -> Result<MachineCapture, ResolveError> {
    let ModelKind::Term = ModelKind::of(source)?;
    resolve_machine_deferred(
        source,
        expected_source_sha256,
        options,
        resource_policy,
        cancel,
    )
    .map(MachineCapture)
}

/// Capture a sealed model and bind it to its fingerprint without decoding it.
pub(crate) fn resolve_machine_deferred(
    source: &Path,
    expected_source_sha256: Option<&RtCommonSha256>,
    options: &ResolveOptions,
    resource_policy: ResourcePolicy,
    cancel: Cancellation,
) -> Result<MachineSnapshot, ResolveError> {
    let semantic_options = options_value()?;
    let builtin_catalog_sha256 = json_digest(
        &serde_json::to_value(fabric_model::breakout::default_connector_catalog())
            .map_err(|error| ResolveError::InvalidArgument(error.to_string()))?,
    );
    let mut initial = Some(InputCapture::with_resource_policy(
        &options.roots,
        options.capture_limits,
        resource_policy,
        cancel.clone(),
    )?);
    let roots = initial.as_ref().expect("initial capture").allowed_roots();
    for attempt in 0..2 {
        let result = (|| {
            let mut inputs = match initial.take() {
                Some(inputs) => inputs,
                None => InputCapture::with_resource_policy(
                    &roots,
                    options.capture_limits,
                    resource_policy,
                    cancel.clone(),
                )?,
            };
            let (entry, seal) = read_native(source, &mut inputs)?;
            if expected_source_sha256.is_some_and(|expected| expected.to_string() != digest(&entry))
            {
                return Err(InputError {
                    kind: InputErrorKind::InputChanged,
                    path: source.into(),
                    message: "entry differs from expected_source_sha256".into(),
                }
                .into());
            }
            let provenance = provenance(&inputs)?;
            // The seal is checked now, against the digest the capture already
            // computed, so nothing derived from this model is served unsealed;
            // decoding later checks it again over the same bytes.
            let sealed = provenance.sha256.to_string();
            let sealed = sealed.strip_prefix("sha256:").unwrap_or(&sealed);
            let ModelKind::Term = ModelKind::of(source)?;
            let model_seal = term_seal(source, sealed, &seal)?;
            let directory = source.parent().expect("captured model parent");
            let path = directory.join(crate::term_certificate::AUTHORITY_MARKER);
            let marker = inputs
                .read_optional_file(&path, InputRole::Helper)
                .map_err(NativeLoadError::Input)?;
            let checked = marker
                .as_deref()
                .map(|marker| {
                    crate::term_certificate::marker_claims_checked(marker, model_seal.model_format)
                })
                .transpose()
                .map_err(|error| NativeLoadError::InvalidSource {
                    path,
                    message: format!("{error:#}"),
                })?
                .unwrap_or(false);
            let term_authority = if checked {
                Some(
                    inputs
                        .read_file(
                            &directory
                                .join(fabric_trust::native_certificate::NATIVE_CERTIFICATE_PATH),
                            InputRole::Helper,
                        )
                        .map_err(NativeLoadError::Input)?,
                )
            } else {
                None
            };
            let fingerprint =
                fingerprint(&inputs, options, &builtin_catalog_sha256, &semantic_options);
            inputs.verify_unchanged()?;
            Ok(MachineSnapshot {
                entry,
                seal,
                term_authority,
                inputs,
                source: provenance,
                engine: options.engine.clone(),
                fingerprint,
                builtin_catalog_sha256: builtin_catalog_sha256.clone(),
                semantic_options: semantic_options.clone(),
            })
        })();
        match result {
            Err(ResolveError::Native(NativeLoadError::Input(ref error)))
                if attempt == 0 && error.kind == InputErrorKind::InputChanged =>
            {
                continue
            }
            other => return other,
        }
    }
    unreachable!("the second attempt always returns")
}
