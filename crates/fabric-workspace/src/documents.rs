//! Strict, versioned codecs for workspace-owned documents (RT-ARCH-045).
//!
//! Workspace metadata, audit rows and latest-document refs use the same
//! envelope discipline as `fabric_reconcile::codec`: the exact kind and the one
//! accepted version (always 1), unknown-field rejection at every depth,
//! canonical bytes only and typed errors. Observed snapshots and
//! reconciliation plans are owned by `fabric_reconcile::{codec, receipt}`;
//! this module binds them to slots via kind- and digest-checked [`LatestRef`]
//! pointers.

use serde::{Deserialize, Serialize};

use fabric_reconcile::codec::{
    decode_document, encode_document, DocumentError, DocumentFormat, Sha256Digest,
};

use crate::{AuditEntry, WorkspaceMeta};

/// Kind of the workspace metadata document (`workspace.json`).
pub const WORKSPACE_META_KIND: &str = "computwin.workspace-meta";
/// The one accepted workspace metadata version.
pub const WORKSPACE_META_VERSION: u32 = 1;
/// Kind of an audit-log row.
pub const AUDIT_ENTRY_KIND: &str = "computwin.audit-entry";
/// The one accepted audit-entry version.
pub const AUDIT_ENTRY_VERSION: u32 = 1;
/// Kind of a latest-document ref. The target document kind is a separate
/// field and is not this identity.
pub const LATEST_REF_KIND: &str = "computwin.workspace-latest-ref";
/// The one accepted latest-ref version.
pub const LATEST_REF_VERSION: u32 = 1;

pub fn encode_meta(meta: &WorkspaceMeta) -> Result<Vec<u8>, DocumentError> {
    encode_document(
        DocumentFormat::Json,
        WORKSPACE_META_KIND,
        WORKSPACE_META_VERSION,
        meta,
    )
}

pub fn decode_meta(bytes: &[u8]) -> Result<WorkspaceMeta, DocumentError> {
    decode_document(
        bytes,
        DocumentFormat::Json,
        WORKSPACE_META_KIND,
        WORKSPACE_META_VERSION,
    )
}

/// One canonical audit row, newline-terminated.
pub fn encode_audit_entry(entry: &AuditEntry) -> Result<Vec<u8>, DocumentError> {
    encode_document(
        DocumentFormat::Json,
        AUDIT_ENTRY_KIND,
        AUDIT_ENTRY_VERSION,
        entry,
    )
}

pub fn decode_audit_entry(row: &[u8]) -> Result<AuditEntry, DocumentError> {
    audit_row_observation::record();
    decode_document(
        row,
        DocumentFormat::Json,
        AUDIT_ENTRY_KIND,
        AUDIT_ENTRY_VERSION,
    )
}

/// Decode a complete audit log. Every row must be a canonical audit document;
/// a malformed, partial or unterminated row rejects the whole log.
pub fn decode_audit_log(bytes: &[u8]) -> Result<Vec<AuditEntry>, AuditLogError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.ends_with(b"\n") {
        return Err(AuditLogError::Unterminated);
    }
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .enumerate()
        .map(|(index, row)| {
            decode_audit_entry(row).map_err(|source| AuditLogError::Row {
                row: index + 1,
                source,
            })
        })
        .collect()
}

/// Decode only the last row of an audit log, numbered as
/// [`decode_audit_log`] numbers it. An empty log has no last row; an
/// unterminated log is rejected. Earlier rows are not read: this is the check
/// before an append (a torn or malformed tail is never extended), and full-log
/// validation stays [`decode_audit_log`].
pub fn decode_audit_log_tail(bytes: &[u8]) -> Result<Option<AuditEntry>, AuditLogError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    if !bytes.ends_with(b"\n") {
        return Err(AuditLogError::Unterminated);
    }
    let body = &bytes[..bytes.len() - 1];
    let start = body
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    let row = bytes.iter().filter(|byte| **byte == b'\n').count();
    decode_audit_entry(&bytes[start..])
        .map(Some)
        .map_err(|source| AuditLogError::Row { row, source })
}

#[derive(Debug, thiserror::Error)]
pub enum AuditLogError {
    #[error("audit log does not end with a complete row")]
    Unterminated,
    #[error("audit log row {row}: {source}")]
    Row { row: usize, source: DocumentError },
}

/// Pointer from a slot to its current document, bound to kind and digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatestRef {
    /// Document kind the target must decode as.
    pub target_kind: String,
    /// File name inside the slot directory.
    pub file: String,
    /// Digest of the target's canonical bytes.
    pub digest: Sha256Digest,
}

pub fn encode_latest_ref(reference: &LatestRef) -> Result<Vec<u8>, DocumentError> {
    encode_document(
        DocumentFormat::Json,
        LATEST_REF_KIND,
        LATEST_REF_VERSION,
        reference,
    )
}

pub fn decode_latest_ref(bytes: &[u8]) -> Result<LatestRef, DocumentError> {
    decode_document(
        bytes,
        DocumentFormat::Json,
        LATEST_REF_KIND,
        LATEST_REF_VERSION,
    )
}

/// Test-only count of audit row decodes. Its `#[cfg(test)]` items stay after
/// all production code (the RT-ARCH-361 scanner reads a file only up to its
/// first `#[cfg(test)]`).
mod audit_row_observation {
    #[cfg(not(test))]
    #[inline(always)]
    pub(super) fn record() {}

    #[cfg(test)]
    pub(super) fn record() {
        COUNT.with(|count| count.set(count.get() + 1));
    }

    #[cfg(test)]
    thread_local! {
        static COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Audit rows decoded on this thread while `run` executes.
    #[cfg(test)]
    pub(crate) fn count(run: impl FnOnce()) -> usize {
        COUNT.with(|count| count.set(0));
        run();
        COUNT.with(std::cell::Cell::get)
    }
}

#[cfg(test)]
pub(crate) use audit_row_observation::count as audit_row_decodes;
