//! Immutable native machine data, separate from session handles and validation authority.

use crate::{
    generated::{RtCommonEngineIdentity, RtCommonSource, RtDependency},
    input::{InputCapture, InputError},
    service::Cancellation,
};
use serde_json::Value;
use std::sync::Arc;

/// A resolved native machine with only shared access to its captured data.
///
/// Construction belongs to the resolver. This object has no session ID and
/// does not assert a checked validation certificate. A session must recheck
/// freshness, enforce lifetime/accounting limits and assign its own handle.
pub struct MachineSnapshot {
    pub(crate) entry: Arc<[u8]>,
    pub(crate) seal: Arc<[u8]>,
    /// Certificate bytes for a captured marker that claims checked authority.
    pub(crate) term_authority: Option<Arc<[u8]>>,
    pub(crate) inputs: InputCapture,
    pub(crate) source: RtCommonSource,
    pub(crate) engine: RtCommonEngineIdentity,
    pub(crate) fingerprint: String,
    pub(crate) builtin_catalog_sha256: String,
    pub(crate) semantic_options: Value,
}

impl MachineSnapshot {
    pub(crate) fn captured_term_authority(&self) -> Option<&[u8]> {
        self.term_authority.as_deref()
    }

    /// The captured model and seal bytes of a deferred snapshot.
    pub(crate) fn captured_model(&self) -> Option<(&[u8], &[u8])> {
        Some((&self.entry, &self.seal))
    }

    /// Canonical captured entry identity, hash and native document format.
    pub fn source(&self) -> &RtCommonSource {
        &self.source
    }

    /// Engine identity supplied by the trusted executable's build configuration.
    pub fn engine(&self) -> &RtCommonEngineIdentity {
        &self.engine
    }

    /// Digest of captured inputs, native build, builtin catalog and semantic options.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Digest of the actual compiled builtin catalog's contents.
    pub fn builtin_catalog_sha256(&self) -> &str {
        &self.builtin_catalog_sha256
    }

    /// Explicit effective loader and materialization options bound into identity.
    pub fn semantic_options(&self) -> &Value {
        &self.semantic_options
    }

    /// Captured dependencies; query ordering/pagination belongs to the session layer.
    pub fn dependencies(&self) -> Vec<RtDependency> {
        self.inputs.dependencies()
    }

    /// Transfer exact captured inputs to another Unix process. This private
    /// payload contains the input closure only, not this native machine or any
    /// validation authority. Receipt requires independently supplied roots and
    /// limits through [`InputCapture::decode_transfer`].
    #[cfg(unix)]
    pub fn encode_input_transfer(
        &self,
        limits: crate::input::TransferLimits,
    ) -> Result<Vec<u8>, InputError> {
        self.inputs.encode_transfer(limits)
    }

    /// Recheck current inputs using this query's cancellation token, without
    /// mutating the snapshot or retaining its original operation's cancellation.
    pub fn verify_unchanged(&self, cancel: Cancellation) -> Result<(), InputError> {
        self.inputs.verify_unchanged_with_cancellation(cancel)
    }

    /// Recheck input identity, lengths and membership without hashing content.
    pub fn verify_structure(&self, cancel: Cancellation) -> Result<(), InputError> {
        self.inputs.verify_structure_with_cancellation(cancel)
    }
}
