//! Local, transport-independent ownership of one native target and its query session.
//!
//! Closing drops all retained data.
use crate::{
    generated::{RtCommonSnapshotRefOutput, RtEntityRef},
    input::InputErrorKind,
    pagination::EncodedReply,
    projection::ProjectionError,
    resolve::ResolveOptions,
    resource_policy::ResourcePolicy,
    service::Cancellation,
};
use sha2::{Digest, Sha256};
use std::{
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
};

/// Local session-state failures preserved for every transport adapter.
#[derive(Debug, thiserror::Error)]
pub enum TargetSessionError {
    #[error("target session is closed")]
    Closed,
    #[error("target session is stale")]
    Stale,
    #[error("export requires known entity kinds")]
    InvalidExportSelection,
    #[error("unsupported target query: {0}")]
    UnsupportedOperation(String),
    #[error("invalid target query request: {0}")]
    InvalidQueryRequest(#[source] crate::contract::ContractError),
    #[error("frozen sessions require native file identity")]
    UnsupportedFrozenMode,
    /// A produced target document does not match its contract schema; an
    /// internal defect, never a caller error.
    #[error("target document does not match {0}: {1}")]
    DocumentContract(&'static str, #[source] crate::contract::ContractError),
}

pub(crate) fn conform_document(
    schema: &'static str,
    value: &serde_json::Value,
) -> Result<(), TargetSessionError> {
    conform(schema, value)
}

/// Check a produced target document against its contract schema before
/// it is returned or published. Documents are not bounded by query limits.
fn conform(schema: &'static str, value: &serde_json::Value) -> Result<(), TargetSessionError> {
    crate::contract::validate_contract(
        &format!("{}{schema}", crate::contract::CONTRACT_BASE),
        value,
        crate::contract::DecodeOptions {
            max_bytes: usize::MAX,
            ..crate::contract::DecodeOptions::default()
        },
    )
    .map(drop)
    .map_err(|error| TargetSessionError::DocumentContract(schema, error))
}

#[cfg(unix)]
pub(crate) struct FrozenFileIdentity {
    path: PathBuf,
    device: u64,
    inode: u64,
}

#[cfg(unix)]
impl FrozenFileIdentity {
    pub(crate) fn capture(path: PathBuf) -> anyhow::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(&path)?;
        anyhow::ensure!(metadata.is_file(), "frozen input is not a file");
        Ok(Self {
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    pub(crate) fn verify(&self) -> anyhow::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(&self.path).map_err(|error| crate::input::InputError {
            kind: InputErrorKind::InputChanged,
            path: self.path.clone(),
            message: error.to_string(),
        })?;
        if !(metadata.is_file() && metadata.dev() == self.device && metadata.ino() == self.inode) {
            return Err(crate::input::InputError {
                kind: InputErrorKind::InputChanged,
                path: self.path.clone(),
                message: "frozen input path was replaced".into(),
            }
            .into());
        }
        Ok(())
    }
}

#[cfg(not(unix))]
pub(crate) struct FrozenFileIdentity;

#[cfg(not(unix))]
impl FrozenFileIdentity {
    pub(crate) fn verify(&self) -> anyhow::Result<()> {
        Err(TargetSessionError::UnsupportedFrozenMode.into())
    }
}

/// Receipt for a complete, durable scoped JSON-lines export.
#[derive(Debug, serde::Serialize)]
pub struct TargetExportReceipt {
    pub version: u32,
    pub format: &'static str,
    /// Development query contract version of every exported record.
    pub query_contract_version: u32,
    pub complete: bool,
    pub path: PathBuf,
    pub snapshot_fingerprint: String,
    pub kinds: Vec<String>,
    pub bytes: u64,
    pub records: u64,
    pub sha256: String,
    /// The materialized evidence the exported records cite by digest
    /// (`"evidence": "materialized"`), published beside the export so it
    /// outlives the session. Only this receipt names its location, so the
    /// records are byte-identical whatever the destination.
    pub evidence: TargetExportEvidence,
}

/// Durable copy of the session's materialized evidence, published with an
/// export as `<export file name>.evidence.sqlite`.
#[derive(Debug, serde::Serialize)]
pub struct TargetExportEvidence {
    pub path: PathBuf,
    /// The published copy's `file:` URI.
    pub uri: String,
    pub bytes: u64,
    /// The digest exported materialized references carry.
    pub sha256: String,
}

/// Make every source reference naming the session's private evidence at
/// `from` location-free: drop its `uri` and mark it
/// `"evidence": "materialized"`, so it cites the evidence by its `sha256`
/// alone.
fn detach_evidence_uri(value: &mut serde_json::Value, from: &str) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("uri").and_then(serde_json::Value::as_str) == Some(from) {
                map.remove("uri");
                map.insert(
                    "evidence".into(),
                    serde_json::Value::String("materialized".into()),
                );
            }
            for item in map.values_mut() {
                detach_evidence_uri(item, from);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                detach_evidence_uri(item, from);
            }
        }
        _ => {}
    }
}

/// Replace every source-reference URI naming the session's private evidence
/// with the published copy's URI.
fn rewrite_evidence_uri(value: &mut serde_json::Value, from: &str, to: &str) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("uri").and_then(serde_json::Value::as_str) == Some(from) {
                map.insert("uri".into(), serde_json::Value::String(to.into()));
            }
            for item in map.values_mut() {
                rewrite_evidence_uri(item, from, to);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                rewrite_evidence_uri(item, from, to);
            }
        }
        _ => {}
    }
}

fn sealed_evidence_source(
    term: &crate::term_session::TermSession,
) -> anyhow::Result<(PathBuf, String, u64, String, String)> {
    let source = term.snapshot.source();
    let uri = source.uri.to_string();
    let path = url::Url::parse(&uri)?
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("invalid sealed evidence path"))?;
    let bytes = std::fs::metadata(&path)?.len();
    Ok((
        path,
        uri,
        bytes,
        source.sha256.to_string(),
        term.handle.fingerprint.to_string(),
    ))
}

fn copy_export_evidence(
    input: &Path,
    output: &mut std::fs::File,
    cancel: &Cancellation,
) -> anyhow::Result<(u64, String)> {
    let mut input = std::fs::File::open(input)?;
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 65536];
    let mut writer = BufWriter::new(output);
    loop {
        if cancel.is_cancelled() {
            anyhow::bail!("target export cancelled");
        }
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        writer.write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
        bytes = bytes
            .checked_add(count as u64)
            .ok_or_else(|| anyhow::anyhow!("evidence byte count overflow"))?;
    }
    writer.flush()?;
    Ok((bytes, format!("sha256:{:x}", digest.finalize())))
}

/// Snapshot-bound mapping from a transient evidence URI to a durable copy.
#[derive(Debug, serde::Serialize)]
pub struct TargetEvidenceReceipt {
    pub version: u32,
    pub format: &'static str,
    pub complete: bool,
    pub path: PathBuf,
    pub original_uri: String,
    pub snapshot_fingerprint: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Versioned local programming description, distinct from the shared resolve reply.
/// Construction is native and source-bound; callers cannot supply hardware facts.
pub struct TargetDescription(serde_json::Value);

impl TargetDescription {
    pub(crate) fn new(value: serde_json::Value) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &serde_json::Value {
        &self.0
    }
}

/// The largest `page_size` a target query admits.
pub const MAX_PAGE_SIZE: usize = 1000;

/// An explicitly owned local session; no background daemon or network listener.
pub struct TargetSession {
    term: Option<crate::term_session::TermSession>,
}

impl TargetSession {
    /// Load and open a sealed native model (`model.sqlite`) once.
    pub fn open(source: &Path, options: &ResolveOptions) -> anyhow::Result<Self> {
        Self::open_with_mode(source, options, false)
    }

    /// Open an explicitly frozen snapshot. Compact reads report the captured
    /// model, not current source state; call `verify_current` before relying
    /// on source freshness. Exports retain strict publication checks.
    pub fn open_frozen(source: &Path, options: &ResolveOptions) -> anyhow::Result<Self> {
        Self::open_with_mode(source, options, true)
    }

    fn open_with_mode(
        source: &Path,
        options: &ResolveOptions,
        frozen: bool,
    ) -> anyhow::Result<Self> {
        let crate::native::ModelKind::Term = crate::native::ModelKind::of(source)?;
        Ok(Self {
            term: Some(crate::term_session::TermSession::open(
                source, options, frozen,
            )?),
        })
    }

    fn term(&self) -> Result<&crate::term_session::TermSession, TargetSessionError> {
        self.term.as_ref().ok_or(TargetSessionError::Closed)
    }

    /// The authenticated model already held by this session, also used for query hints.
    pub fn captured_term_model(
        &self,
    ) -> anyhow::Result<Option<std::sync::Arc<fabric_engine::model_store::StoredModel>>> {
        let term = self.term()?;
        Ok(Some(
            term.with_freshness(Cancellation::default(), |_| {
                Ok(term.machine().records().shared_model())
            })?,
        ))
    }

    /// Resolve a physical path to the owner and component ID required by target queries.
    pub fn internal_component_at(&self, path: &str) -> anyhow::Result<Option<RtEntityRef>> {
        let term = self.term()?;
        term.with_freshness_result(Cancellation::default(), |_| {
            let Some(found) = term
                .machine()
                .locate(crate::term_machine::EntityKind::InternalComponent, path)?
            else {
                return Ok(None);
            };
            Ok(Some(serde_json::from_value(term.identity(&found)?.0)?))
        })
    }

    /// The session's snapshot handle, without a freshness boundary: a request
    /// bound to it is still checked by the query it is sent to.
    pub fn snapshot_handle(&self) -> anyhow::Result<RtCommonSnapshotRefOutput> {
        Ok(self.term()?.snapshot_handle())
    }

    /// Verify original input and evidence bytes; a failed integrity check
    /// permanently invalidates this session. Cancellation alone is retryable.
    pub fn verify_current(&self, cancel: Cancellation) -> anyhow::Result<()> {
        Ok(self.term()?.verify_current(cancel)?)
    }

    /// Shared resolve metadata of the current development contract, retained for internal adapters and ready messages.
    pub fn resolve_metadata(&self, cancel: Cancellation) -> anyhow::Result<EncodedReply> {
        Ok(self.term()?.resolve_metadata(cancel)?)
    }

    /// Compact local programming description with explicit format/version identity.
    /// Runtime remains unknown unless separately admitted by a named guide contract.
    pub fn describe(&self, cancel: Cancellation) -> anyhow::Result<TargetDescription> {
        Ok(self.term()?.describe(cancel)?)
    }

    /// Compact source-bound hardware groups; runtime semantics stay unknown
    /// until a separate verified runtime contract supplies them.
    pub fn programming_brief(&self, cancel: Cancellation) -> anyhow::Result<serde_json::Value> {
        Ok(self.term()?.programming_brief(cancel)?)
    }

    /// Dispatch a query-contract request without a transport envelope. `request`
    /// is the raw request text, decoded strictly: duplicate keys are rejected,
    /// the schema and cross-field semantics are checked, and integral spellings
    /// such as `2.0` become integers.
    pub fn query(
        &self,
        operation: &str,
        request: &str,
        cancel: Cancellation,
    ) -> anyhow::Result<EncodedReply> {
        fn decode<T: crate::contract::Contract>(request: &str) -> Result<T, TargetSessionError> {
            let page_limits = crate::pagination::PageLimits::default();
            let limits = serde_json::json!({
                "default_page_size": page_limits.default_page_size,
                "max_page_size": page_limits.max_page_size,
                "max_payload_bytes": page_limits.max_payload_bytes,
                "max_input_bytes": 1,
                "max_indexed_records": 1,
                "max_cached_snapshots": 1,
                "max_cache_bytes": 1,
                "idle_expiry_ms": 1,
                "active_workers": 1,
                "queue_size": 0,
                "deadline_ms": 1,
            });
            crate::contract::decode_typed(
                request,
                crate::contract::DecodeOptions {
                    limits: Some(&limits),
                    max_bytes: page_limits.max_payload_bytes,
                    resource_policy: ResourcePolicy::Enforced,
                    ..crate::contract::DecodeOptions::default()
                },
            )
            .map_err(TargetSessionError::InvalidQueryRequest)
        }
        if !matches!(
            operation,
            "list" | "inspect" | "connections" | "dependencies" | "validate"
        ) {
            return Err(TargetSessionError::UnsupportedOperation(operation.to_owned()).into());
        }
        let term = self.term()?;
        use crate::generated::*;
        macro_rules! query {
            ($method:ident, $request:ty) => {{
                let request: $request = decode(request)?;
                term.query_in_snapshot(&request.snapshot, cancel, |cancel| {
                    term.$method(&request, cancel)
                })?
            }};
        }
        Ok(match operation {
            "list" => query!(list_entities_inner, RtListComponentsRequest),
            "dependencies" => query!(list_dependencies_inner, RtListDependenciesRequest),
            "connections" => query!(list_connections_inner, RtConnectionsRequest),
            "inspect" => query!(inspect_inner, RtInspectRequest),
            "validate" => query!(validate_inner, RtValidateRequest),
            other => {
                return Err(crate::term_session::TermSessionError::Unsupported(format!(
                    "the {other} operation"
                ))
                .into())
            }
        })
    }

    /// Write complete selected detail records without passing them through the
    /// protocol. The temporary file is removed on every failure; publication
    /// never overwrites an existing path.
    pub fn export(
        &self,
        kinds: &[&str],
        destination: &Path,
        cancel: Cancellation,
    ) -> anyhow::Result<TargetExportReceipt> {
        let allowed = [
            "device",
            "fabric_port",
            "internal_component",
            "internal_port",
            "cable",
            "service_resource",
            "panel",
            "panel_port",
            "rack_equipment",
            "rack",
            "reachability_domain",
            "relation",
        ];
        if kinds.is_empty() || !kinds.iter().all(|k| allowed.contains(k)) {
            return Err(TargetSessionError::InvalidExportSelection.into());
        }
        let term = self.term()?;
        anyhow::ensure!(
            !cancel.is_cancelled(),
            crate::term_session::TermSessionError::Cancelled
        );
        term.verify_current(cancel.clone())?;
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = destination
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("export destination has no file name"))?;
        let mut evidence_name = file_name.to_owned();
        evidence_name.push(".evidence.sqlite");
        let evidence_path = destination.with_file_name(&evidence_name);
        let evidence_uri = crate::file_uri::encode(&parent.canonicalize()?.join(&evidence_name))
            .map_err(|_| anyhow::anyhow!("invalid export evidence path"))?;
        let (artifact_path, session_uri, artifact_bytes, artifact_digest, fingerprint) =
            sealed_evidence_source(term)?;
        let mut evidence = tempfile::NamedTempFile::new_in(parent)?;
        let (evidence_bytes, digest) =
            copy_export_evidence(&artifact_path, evidence.as_file_mut(), &cancel)?;
        if evidence_bytes != artifact_bytes || digest != artifact_digest {
            term.verify_current(cancel.clone())?;
            anyhow::bail!("materialized evidence changed during export");
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        #[cfg(all(test, unix))]
        let partial = temporary.path().to_owned();
        let write_record = |writer: &mut BufWriter<&mut std::fs::File>,
                            count: &mut u64,
                            record: serde_json::Value|
         -> Result<(), ProjectionError> {
            let mut record = record;
            detach_evidence_uri(&mut record, &session_uri);
            serde_json::to_writer(&mut *writer, &record)?;
            writer.write_all(b"\n")?;
            *count = count
                .checked_add(1)
                .ok_or_else(|| std::io::Error::other("export record count overflow"))?;
            #[cfg(all(test, unix))]
            evidence_export_tests::observe_export_record(writer, &partial, *count)?;
            Ok(())
        };
        let records = {
            let mut writer = BufWriter::new(temporary.as_file_mut());
            let mut count = 0u64;
            term.visit_export_records(kinds, parent, &cancel, |record| {
                Ok(write_record(&mut writer, &mut count, record)?)
            })?;
            writer.flush()?;
            count
        };
        let mut digest = Sha256::new();
        let mut file = temporary.reopen()?;
        let mut buffer = [0u8; 65536];
        let mut bytes = 0u64;
        loop {
            if cancel.is_cancelled() {
                anyhow::bail!("target export cancelled");
            }
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            bytes = bytes
                .checked_add(count as u64)
                .ok_or_else(|| anyhow::anyhow!("export byte count overflow"))?;
        }
        self.verify_current(cancel)?;
        let receipt = TargetExportReceipt {
            version: 1,
            format: "computwin.target-export-jsonl.v1",
            query_contract_version: crate::contract::CONTRACT_VERSION,
            complete: true,
            path: destination.to_owned(),
            snapshot_fingerprint: fingerprint,
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            bytes,
            records,
            sha256: format!("{:x}", digest.finalize()),
            evidence: TargetExportEvidence {
                path: evidence_path,
                uri: evidence_uri,
                bytes: evidence_bytes,
                sha256: artifact_digest,
            },
        };
        conform(
            "target-export-receipt.schema.json",
            &serde_json::to_value(&receipt)?,
        )?;
        let blocked = |path: &Path, what: &str, error: tempfile::PersistError| {
            let exists = error.error.kind() == std::io::ErrorKind::AlreadyExists;
            anyhow::Error::from(error.error).context(if exists {
                format!(
                    "{what} {} already exists; target export never overwrites it: \
                     remove it or choose another output path",
                    path.display()
                )
            } else {
                format!("cannot publish {what} {}", path.display())
            })
        };
        evidence
            .persist_noclobber(&receipt.evidence.path)
            .map_err(|error| blocked(&receipt.evidence.path, "export evidence", error))?;
        if let Err(error) = temporary.persist_noclobber(destination) {
            let _ = std::fs::remove_file(&receipt.evidence.path);
            return Err(blocked(destination, "export file", error));
        }
        Ok(receipt)
    }

    /// Preserve the exact sealed model database without changing its digest.
    #[cfg(unix)]
    pub fn export_evidence(
        &self,
        destination: &Path,
        cancel: Cancellation,
    ) -> anyhow::Result<TargetEvidenceReceipt> {
        let term = self.term()?;
        term.verify_current(cancel.clone())?;
        let (source, original_uri, expected_bytes, sha256, snapshot_fingerprint) =
            sealed_evidence_source(term)?;
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        let (bytes, copied_digest) =
            copy_export_evidence(&source, temporary.as_file_mut(), &cancel)?;
        term.verify_current(cancel)?;
        anyhow::ensure!(
            bytes == expected_bytes && copied_digest == sha256,
            "materialized evidence changed during export"
        );
        let receipt = TargetEvidenceReceipt {
            version: 1,
            format: "computwin.target-evidence.v1",
            complete: true,
            path: destination.to_owned(),
            original_uri,
            snapshot_fingerprint,
            bytes,
            sha256,
        };
        conform(
            "target-evidence-receipt.schema.json",
            &serde_json::to_value(&receipt)?,
        )?;
        temporary.persist_noclobber(destination).map_err(|error| {
            anyhow::Error::new(error.error)
                .context(format!("cannot write {}", destination.display()))
        })?;
        Ok(receipt)
    }

    /// Evidence export requires a platform with native file identity checks.
    #[cfg(not(unix))]
    pub fn export_evidence(
        &self,
        _destination: &Path,
        _cancel: Cancellation,
    ) -> anyhow::Result<TargetEvidenceReceipt> {
        anyhow::bail!("durable target evidence export is unsupported on this platform")
    }

    /// A term reply cites the sealed model itself, which outlives the session.
    pub fn detach_reply_evidence(&self, _reply: &mut serde_json::Value) -> anyhow::Result<()> {
        let _ = self.term()?;
        Ok(())
    }

    /// Publish the sealed model at `destination` and make `reply` name it.
    pub fn publish_reply_evidence(
        &self,
        reply: &mut serde_json::Value,
        destination: &Path,
        cancel: Cancellation,
    ) -> anyhow::Result<TargetEvidenceReceipt> {
        let term = self.term()?;
        let fingerprint = term.handle.fingerprint.to_string();
        anyhow::ensure!(
            reply["snapshot"]["fingerprint"].as_str() == Some(fingerprint.as_str()),
            "reply does not belong to this session's snapshot"
        );
        let receipt = self.export_evidence(destination, cancel)?;
        let published = destination
            .canonicalize()
            .ok()
            .and_then(|path| crate::file_uri::encode(&path).ok());
        let Some(published) = published else {
            let _ = std::fs::remove_file(destination);
            anyhow::bail!("invalid evidence path {}", destination.display());
        };
        rewrite_evidence_uri(reply, &receipt.original_uri, &published);
        Ok(receipt)
    }

    /// Read the verified term structure for a fold that never enumerates placements.
    pub fn read_term_model<T>(
        &self,
        cancel: Cancellation,
        read: impl FnOnce(&fabric_model::normalized::Model) -> anyhow::Result<T>,
    ) -> anyhow::Result<Option<T>> {
        let term = self.term()?;
        term.with_freshness_result(cancel, |_| Ok(Some(read(term.machine.records().model())?)))
    }

    /// Visit one owned view for each represented term and context, with its exact multiplicity.
    pub fn visit_owned_term_views(
        &self,
        cancel: Cancellation,
        mut visit: impl FnMut(u128, &fabric_model::materialized::MaterializedView) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        self.visit_term_groups(cancel, |machine, group| {
            let view = machine.view_at(&group.example)?;
            visit(group.count, &view)
        })
    }

    /// Visit cables owned by one term context alongside the logical routes that traverse them.
    pub fn visit_owned_term_cables(
        &self,
        cancel: Cancellation,
        mut visit: impl FnMut(
            u128,
            &str,
            &fabric_engine::scoped_records::CableRecord,
            &[fabric_model::internal_topology::InternalFabricLink],
        ) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        self.visit_term_groups(cancel, |machine, group| {
            let records = machine.records();
            let (prefix, cables) =
                records.term_cables(group.term, group.context, crate::resolve::MATERIALIZATION)?;
            for cable in cables {
                let links = records.cable_fabric_links(&cable.cable.id)?;
                visit(group.count, &prefix, &cable, &links)?;
            }
            Ok(())
        })
    }

    fn visit_term_groups(
        &self,
        cancel: Cancellation,
        mut visit: impl FnMut(
            &crate::term_machine::TermMachine,
            &crate::term_machine::TermGroup,
        ) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        let term = self.term()?;
        term.with_freshness_result(cancel, |cancel| {
            for group in term.machine.term_groups() {
                if cancel.is_cancelled() {
                    return Err(crate::term_session::TermSessionError::Cancelled.into());
                }
                visit(&term.machine, &group)?;
            }
            Ok(true)
        })
    }

    /// Read an ordinary fabric port's owning device together with its scoped topology and
    /// hierarchy rows.
    pub fn read_term_port_owner<T>(
        &self,
        path: &str,
        cancel: Cancellation,
        read: impl FnOnce(
            &fabric_model::materialized::MvDevice,
            &fabric_model::materialized::MaterializedView,
            &[fabric_model::GraphHierarchyNodeDef],
        ) -> anyhow::Result<T>,
    ) -> anyhow::Result<Option<T>> {
        let term = self.term()?;
        term.with_freshness_result(cancel, |_| {
            let Some(port) = term
                .machine
                .locate(crate::term_machine::EntityKind::FabricPort, path)?
            else {
                return Ok(None);
            };
            let view = term.machine.view_at(&port.owner)?;
            let mut owners = view
                .devices
                .iter()
                .filter(|device| device.ports.iter().any(|port| port.path == path));
            let Some(device) = owners.next() else {
                return Ok(None);
            };
            anyhow::ensure!(
                owners.next().is_none(),
                "fabric port has multiple owning devices"
            );
            let fabric = term.machine.fabric_at(&port.owner)?;
            let value = read(device, &view, &fabric.graph_hierarchy)?;
            Ok(Some(value))
        })
    }

    /// Read the fabric links at a native terminal after checking its exact owning device and
    /// ordinary fabric port bank.
    pub fn term_fabric_port_links(
        &self,
        owner: &str,
        path: &str,
        cancel: Cancellation,
    ) -> anyhow::Result<Option<Vec<fabric_model::internal_topology::InternalFabricLink>>> {
        let term = self.term()?;
        term.with_freshness_result(cancel, |_| {
            let Some(device) = term
                .machine
                .locate(crate::term_machine::EntityKind::Device, owner)?
            else {
                return Ok(None);
            };
            let view = term.machine.view_at(&device.owner)?;
            let ports = view
                .devices
                .iter()
                .filter(|device| device.path == owner)
                .flat_map(|device| &device.ports)
                .filter(|port| port.path == path)
                .count();
            if ports != 1 {
                return Ok(None);
            }
            let links = term.machine.records().terminal_fabric_links(path)?;
            Ok(Some(links))
        })
    }

    /// Release retained data and artifacts. Repeated close is harmless.
    pub fn close(&mut self) {
        self.term.take();
    }
}

#[cfg(test)]
mod conform_tests {
    #[test]
    fn a_malformed_target_document_is_a_typed_contract_failure() {
        let receipt = serde_json::json!({"format":"computwin.target-evidence.v1","version":1,
            "complete":true,"path":"/e.sqlite","original_uri":"file:///m.sqlite",
            "snapshot_fingerprint":format!("sha256:{}", "0".repeat(64)),
            "bytes":1,"sha256":format!("sha256:{}", "0".repeat(64))});
        super::conform("target-evidence-receipt.schema.json", &receipt).unwrap();
        let mut bare = receipt;
        bare["sha256"] = serde_json::json!("0".repeat(64));
        assert!(matches!(
            super::conform("target-evidence-receipt.schema.json", &bare),
            Err(super::TargetSessionError::DocumentContract(
                "target-evidence-receipt.schema.json",
                _
            ))
        ));
    }
}

#[cfg(all(test, unix))]
pub(crate) mod evidence_export_tests {
    use super::*;

    type ExportRecordObserver = Box<dyn FnMut(&Path, u64)>;
    thread_local! {
        static EXPORT_RECORD_OBSERVER: std::cell::RefCell<Option<ExportRecordObserver>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn observe_export_record(
        writer: &mut impl Write,
        partial: &Path,
        records: u64,
    ) -> std::io::Result<()> {
        EXPORT_RECORD_OBSERVER.with(|observer| {
            if let Some(observer) = observer.borrow_mut().as_mut() {
                writer.flush()?;
                observer(partial, records);
            }
            Ok(())
        })
    }

    fn fixture() -> (tempfile::TempDir, TargetSession) {
        let input = tempfile::tempdir().unwrap();
        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/development-context/designs/scoped-entities/design.v");
        fabric_engine::model_store::physical::build_archive(
            &design,
            input.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let source = input.path().join(fabric_engine::model_store::MODEL_FILE);
        let options = ResolveOptions {
            roots: vec![input.path().to_owned()],
            capture_limits: crate::input::CaptureLimits::default(),
            engine: serde_json::from_value(
                serde_json::json!({"version":"native-test","build_id":"native-tests"}),
            )
            .unwrap(),
        };
        let session = TargetSession::open_frozen(&source, &options).unwrap();
        (input, session)
    }

    #[test]
    fn selected_export_midstream_cancellation_removes_partial_file_and_allows_retry() {
        use std::{cell::Cell, rc::Rc};
        let (_input, session) = fixture();
        let output = tempfile::tempdir().unwrap();
        let destination = output.path().join("devices.jsonl");
        let before = session
            .describe(Cancellation::default())
            .unwrap()
            .value()
            .clone();
        let cancel = Cancellation::default();
        let signal = cancel.clone();
        let observed = Rc::new(Cell::new(0));
        let progress = observed.clone();
        EXPORT_RECORD_OBSERVER.with(|observer| {
            *observer.borrow_mut() = Some(Box::new(move |partial, records| {
                assert_eq!(
                    records, 1,
                    "cancellation must stop before the second record"
                );
                let bytes = std::fs::read(partial).unwrap();
                assert!(
                    !bytes.is_empty(),
                    "cancel only after bytes reach the temporary file"
                );
                let rows: Vec<serde_json::Value> = std::str::from_utf8(&bytes)
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0]["entity"]["kind"], "device");
                progress.set(records);
                signal.cancel();
            }));
        });
        let result = session.export(&["device"], &destination, cancel);
        EXPORT_RECORD_OBSERVER.with(|observer| observer.borrow_mut().take());
        assert_eq!(observed.get(), 1, "first written record was never observed");
        assert!(
            result.is_err(),
            "cancelled export must not publish a receipt"
        );
        assert!(!destination.exists());
        assert_eq!(
            std::fs::read_dir(output.path()).unwrap().count(),
            0,
            "partial export leaked"
        );
        assert_eq!(
            session.describe(Cancellation::default()).unwrap().value(),
            &before
        );
        let receipt = session
            .export(&["device"], &destination, Cancellation::default())
            .unwrap();
        assert!(receipt.complete);
        assert!(receipt.records >= 2);
        assert_eq!(
            receipt.bytes,
            std::fs::metadata(&destination).unwrap().len()
        );
        // The export and the evidence published beside it.
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 2);
    }
}
