//! Authenticated, byte-bounded pages over immutable ordered record catalogs.
//!
//! Callers select the complete filtered catalog and supply truthful native
//! metadata. The pager validates wire shape, record identity and request matching;
//! it does not establish native membership, validation authority or freshness.

use crate::resource_policy::ResourcePolicy;
use crate::{
    contract::{decode_contract, validate_contract, ContractError, DecodeOptions},
    contract_semantics::{canonical, identity, relation_identity},
    generated::{
        RtConnectionsRequest, RtListComponentsRequest, RtListDependenciesRequest, RtValidateRequest,
    },
    projection::ProjectionError,
    service::Cancellation,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{self, Write};

#[path = "pagination_cursor.rs"]
mod cursor;

const SAFE_COUNT: u64 = 9_007_199_254_740_991;
use crate::contract::CONTRACT_BASE as BASE;

/// Paging defaults and ceiling for the entire serialized structured result.
#[derive(Clone, Copy)]
pub struct PageLimits {
    /// Default count when the request omits page_size.
    pub default_page_size: usize,
    /// Largest admitted requested count.
    pub max_page_size: usize,
    /// Complete JSON payload, including metadata and cursor.
    pub max_payload_bytes: usize,
}

impl Default for PageLimits {
    fn default() -> Self {
        Self {
            default_page_size: 100,
            max_page_size: crate::target_session::MAX_PAGE_SIZE,
            max_payload_bytes: 262_144,
        }
    }
}

/// Admission bounds for retained ordering keys, excluding allocator overhead.
#[derive(Clone, Copy)]
pub struct PageIndexLimits {
    /// Maximum number of keys.
    pub max_records: usize,
    /// Aggregate canonical key bytes; numeric sequences count as eight bytes.
    pub max_key_bytes: usize,
}

/// Contract ordering for one row; identity keys exclude additive output fields.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PageKey {
    /// Canonical identity JSON, compared by unescaped UTF-8 bytes.
    Identity(String),
    /// Exact validation-ledger sequence, compared numerically.
    Sequence(u64),
}

/// Paged operation, fixing the request/response schemas and ordering semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageOperation {
    /// Entity summaries.
    Entities,
    /// Captured source dependencies.
    Dependencies,
    /// Explicit incident relations.
    Connections,
    /// Complete-ledger validation findings.
    Validation,
}

impl PageOperation {
    fn stem(self) -> &'static str {
        match self {
            Self::Entities => "list-components",
            Self::Dependencies => "list-dependencies",
            Self::Connections => "connections",
            Self::Validation => "validate",
        }
    }

    /// Whether `next` strictly follows `previous` in this operation's order: entities in natural
    /// path order (`identity_order`), every other key in byte or numeric order.
    pub fn ascends(self, previous: &PageKey, next: &PageKey) -> bool {
        match (self, previous, next) {
            (Self::Entities, PageKey::Identity(a), PageKey::Identity(b)) => {
                crate::identity_order::compare_identities(a, b).is_lt()
            }
            (Self::Connections, PageKey::Identity(a), PageKey::Identity(b)) => {
                crate::identity_order::compare_relations(a, b).is_lt()
            }
            _ => previous < next,
        }
    }

    /// Extract the contract identity from a record, excluding additive fields.
    /// This is not record validation; page publication validates the full result.
    pub fn key(self, item: &Value) -> Result<PageKey, PageError> {
        let entity_kind = |value: &Value| match value["kind"].as_str() {
            Some(
                "device"
                | "panel"
                | "rack_equipment"
                | "rack"
                | "panel_port"
                | "fabric_port"
                | "internal_component"
                | "internal_port"
                | "cable"
                | "service_resource"
                | "reachability_domain",
            ) => Ok(()),
            _ => Err(PageError::RecordIdentity),
        };
        let value = match self {
            Self::Entities => {
                entity_kind(&item["entity"])?;
                identity(&item["entity"])
            }
            Self::Connections => {
                match item["kind"].as_str() {
                    Some("fabric_binding") => {
                        entity_kind(&item["internal"])?;
                        entity_kind(&item["fabric_port"])?;
                    }
                    Some(
                        "internal_link"
                        | "fabric_link"
                        | "fabric_transit"
                        | "physical_cable"
                        | "logical_internal_link"
                        | "cable_assembly",
                    ) => {}
                    _ => return Err(PageError::RecordIdentity),
                }
                relation_identity(item)
            }
            Self::Dependencies => match item["kind"].as_str() {
                Some("directory_entry") => {
                    json!({"kind":item["kind"],"directory_uri":item["directory_uri"],"name":item["name"]})
                }
                Some("file" | "directory") => json!({"kind":item["kind"],"uri":item["uri"]}),
                _ => return Err(PageError::RecordIdentity),
            },
            Self::Validation => {
                return item["sequence"]
                    .as_u64()
                    .filter(|n| *n <= SAFE_COUNT)
                    .map(PageKey::Sequence)
                    .ok_or(PageError::RecordIdentity)
            }
        };
        Ok(PageKey::Identity(canonical(&value)))
    }
}

/// A typed operation request. The caller supplies an already-filtered catalog.
pub enum PageRequest<'a> {
    /// Entity list arguments.
    Entities(&'a RtListComponentsRequest),
    /// Dependency list arguments.
    Dependencies(&'a RtListDependenciesRequest),
    /// Incident-relation arguments.
    Connections(&'a RtConnectionsRequest),
    /// Validation policy and paging arguments.
    Validation(&'a RtValidateRequest),
}

impl PageRequest<'_> {
    fn operation(&self) -> PageOperation {
        match self {
            Self::Entities(_) => PageOperation::Entities,
            Self::Dependencies(_) => PageOperation::Dependencies,
            Self::Connections(_) => PageOperation::Connections,
            Self::Validation(_) => PageOperation::Validation,
        }
    }
    fn value(&self) -> Value {
        match self {
            Self::Entities(r) => serde_json::to_value(r),
            Self::Dependencies(r) => serde_json::to_value(r),
            Self::Connections(r) => serde_json::to_value(r),
            Self::Validation(r) => serde_json::to_value(r),
        }
        .expect("typed request serializes")
    }
}

/// A failed page is never published as clipped success.
#[derive(Debug, thiserror::Error)]
pub enum PageError {
    /// Configured counts and byte budgets must be positive and representable.
    #[error("invalid pagination limits")]
    InvalidLimit,
    /// An immutable key catalog exceeds its admission budget.
    #[error("pagination index resource limit exceeded")]
    ResourceLimit,
    /// Keys must be unique, strictly ordered and of the operation's key kind.
    #[error("invalid pagination catalog ordering")]
    InvalidOrder,
    /// The supplied catalog does not correspond to the request's operation.
    #[error("pagination operation does not match catalog")]
    OperationMismatch,
    /// The requested count exceeds the advertised maximum.
    #[error("requested page size exceeds configured maximum")]
    InvalidPageSize,
    /// Malformed, modified, foreign or argument-mismatched continuation.
    #[error("invalid pagination cursor")]
    InvalidCursor,
    /// Metadata must be an object without fields owned by the page assembler.
    #[error("invalid pagination metadata")]
    InvalidMetadata,
    /// The returned native record must match its exact catalog identity.
    #[error("projected record does not match pagination identity")]
    RecordIdentity,
    /// No complete row or empty result can fit. Preserve this suggestion in
    /// the service's RESULT_TOO_LARGE response instead of clipping JSON.
    #[error(
        "result too large: request a narrower projection or raise the configured payload limit"
    )]
    ResultTooLarge,
    /// Cooperative cancellation; a worker owner must also stop native work.
    #[error("pagination cancelled")]
    Cancelled,
    /// A process-private cursor key could not be initialized.
    #[error("cursor entropy unavailable: {0}")]
    Entropy(String),
    /// Generated shapes and cross-field semantics reject the request.
    #[error(transparent)]
    Contract(#[from] ContractError),
    /// The server's own reply violates the contract: a CompuTwin defect, not a
    /// bad request. Never constructed implicitly from a request-side failure.
    #[error("reply violates the query contract: {0}")]
    ResultContract(#[source] ContractError),
    /// The underlying native record cannot be projected.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    /// JSON encoding failed independently of the configured bounds.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn checkpoint(cancel: &Cancellation) -> Result<(), PageError> {
    if cancel.is_cancelled() {
        Err(PageError::Cancelled)
    } else {
        Ok(())
    }
}

/// Immutable ordered identities; native records are projected only when needed.
/// Keys add retained storage which the session cache must account for.
pub struct PagePlan {
    operation: PageOperation,
    keys: Vec<PageKey>,
    key_bytes: usize,
    digest: [u8; 32],
}

impl PagePlan {
    /// Admit a complete catalog, rejecting duplicates, wrong order and limits.
    /// The service selects membership and filters before constructing this plan.
    pub fn new(
        operation: PageOperation,
        keys: impl IntoIterator<Item = PageKey>,
        limits: PageIndexLimits,
        cancel: Cancellation,
    ) -> Result<Self, PageError> {
        Self::new_with_resource_policy(operation, keys, limits, ResourcePolicy::Enforced, cancel)
    }

    /// Admit a complete catalog under the trusted configured-resource policy.
    pub fn new_with_resource_policy(
        operation: PageOperation,
        keys: impl IntoIterator<Item = PageKey>,
        limits: PageIndexLimits,
        resource_policy: ResourcePolicy,
        cancel: Cancellation,
    ) -> Result<Self, PageError> {
        checkpoint(&cancel)?;
        if limits.max_records == 0
            || limits.max_key_bytes == 0
            || limits.max_records as u64 > SAFE_COUNT
        {
            return Err(PageError::InvalidLimit);
        }
        let mut admitted = Vec::new();
        let mut key_bytes = 0usize;
        let mut sha = Sha256::new();
        sha.update(operation.stem());
        for key in keys {
            checkpoint(&cancel)?;
            let sequence_bytes;
            let bytes = match &key {
                PageKey::Identity(s) if operation != PageOperation::Validation => s.as_bytes(),
                PageKey::Sequence(n)
                    if operation == PageOperation::Validation && *n <= SAFE_COUNT =>
                {
                    sequence_bytes = n.to_be_bytes();
                    &sequence_bytes
                }
                _ => return Err(PageError::InvalidOrder),
            };
            if admitted
                .last()
                .is_some_and(|previous| !operation.ascends(previous, &key))
            {
                return Err(PageError::InvalidOrder);
            }
            key_bytes = key_bytes
                .checked_add(bytes.len())
                .filter(|n| {
                    resource_policy == ResourcePolicy::ReportOnly || *n <= limits.max_key_bytes
                })
                .ok_or(PageError::ResourceLimit)?;
            if admitted.len() as u64 >= SAFE_COUNT
                || (resource_policy == ResourcePolicy::Enforced
                    && admitted.len() >= limits.max_records)
            {
                return Err(PageError::ResourceLimit);
            }
            sha.update((bytes.len() as u64).to_be_bytes());
            sha.update(bytes);
            admitted.push(key);
        }
        checkpoint(&cancel)?;
        Ok(Self {
            operation,
            keys: admitted,
            key_bytes,
            digest: sha.finalize().into(),
        })
    }
    /// Exact count of selected records, before paging.
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    /// Whether the selected catalog is empty.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    /// Canonical key bytes, excluding vector/string allocator overhead.
    pub fn key_bytes(&self) -> usize {
        self.key_bytes
    }
}

/// Session-owned page assembler with a random, unexported HMAC key. Reuse the
/// same instance for continuations; handles, lifetime and freshness stay external.
pub struct Pager {
    limits: PageLimits,
    resource_policy: ResourcePolicy,
    transport_bytes: Option<usize>,
    signer: cursor::Signer,
}

impl Pager {
    /// Create a pager using operating-system entropy, failing if unavailable.
    pub fn new(limits: PageLimits) -> Result<Self, PageError> {
        Self::new_with_resource_policy(limits, ResourcePolicy::Enforced)
    }

    /// Create a pager with advisory or enforced configured allowances.
    pub fn new_with_resource_policy(
        limits: PageLimits,
        resource_policy: ResourcePolicy,
    ) -> Result<Self, PageError> {
        if limits.default_page_size == 0
            || limits.default_page_size > limits.max_page_size
            || limits.max_page_size as u64 > SAFE_COUNT
            || limits.max_payload_bytes == 0
        {
            return Err(PageError::InvalidLimit);
        }
        Ok(Self {
            limits,
            resource_policy,
            transport_bytes: None,
            signer: cursor::Signer::new()?,
        })
    }

    /// Bound every published page by the hard reply-transport ceiling of the
    /// adapter that frames it. Unlike the configured payload allowance, this is
    /// operative under every resource policy: a page that cannot be framed can
    /// never be delivered. Pages shorten (with a continuation) instead of
    /// rejecting valid work; only a single record that cannot fit is
    /// `ResultTooLarge`. The ceiling is bound into continuation cursors.
    pub fn with_transport_ceiling(mut self, bytes: usize) -> Result<Self, PageError> {
        if bytes == 0 {
            return Err(PageError::InvalidLimit);
        }
        self.transport_bytes = Some(bytes);
        Ok(self)
    }

    pub(crate) fn reply_bound(&self) -> (usize, ResourcePolicy) {
        match (self.transport_bytes, self.resource_policy) {
            (Some(bytes), ResourcePolicy::Enforced) => (
                bytes.min(self.limits.max_payload_bytes),
                ResourcePolicy::Enforced,
            ),
            (Some(bytes), ResourcePolicy::ReportOnly) => (bytes, ResourcePolicy::Enforced),
            (None, policy) => (self.limits.max_payload_bytes, policy),
        }
    }

    /// Assemble and validate the complete structured result. Every argument,
    /// snapshot field, metadata field, catalog and ordering version is bound
    /// into its cursor. Argument spelling (including omitted defaults and array
    /// order) must be preserved across requests; only `cursor` may change.
    ///
    /// The callback projects exact catalog records lazily. Run this entire call
    /// inside the snapshot's freshness boundary; do not mutate the returned JSON
    /// in the protocol adapter or its byte-size proof no longer applies.
    pub fn page(
        &self,
        plan: &PagePlan,
        request: PageRequest<'_>,
        mut metadata: Value,
        cancel: Cancellation,
        mut project: impl FnMut(&PageKey) -> Result<Value, PageError>,
    ) -> Result<EncodedPage, PageError> {
        checkpoint(&cancel)?;
        if plan.operation != request.operation() {
            return Err(PageError::OperationMismatch);
        }
        let request = request.value();
        let stem = plan.operation.stem();
        validate_contract(
            &format!("{BASE}{stem}.request.schema.json"),
            &request,
            DecodeOptions::default(),
        )?;
        let size = request
            .get("page_size")
            .and_then(Value::as_u64)
            .map(|n| usize::try_from(n).map_err(|_| PageError::InvalidPageSize))
            .transpose()?
            .unwrap_or(self.limits.default_page_size);
        if size > self.limits.max_page_size {
            return Err(PageError::InvalidPageSize);
        }
        let fields = metadata.as_object_mut().ok_or(PageError::InvalidMetadata)?;
        for key in [
            "contract_version",
            "status",
            "items",
            "returned_count",
            "next_cursor",
            "total_count",
        ] {
            if fields.contains_key(key) {
                return Err(PageError::InvalidMetadata);
            }
        }
        fields.insert(
            "contract_version".into(),
            json!(crate::contract::CONTRACT_VERSION),
        );
        fields.insert("status".into(), json!("ok"));
        fields.insert("items".into(), json!([]));
        fields.insert("returned_count".into(), json!(0));
        fields.insert("total_count".into(), json!(0));
        fields.insert("next_cursor".into(), Value::Null);
        let schema = format!("{BASE}{stem}.response.schema.json");
        // Validate metadata with an empty hypothetical catalog, before any row
        // projection. This temporary envelope is never published.
        let preview = encode(&metadata, self.operative_bytes(), &cancel)?;
        let options = DecodeOptions {
            request: Some(&request),
            max_bytes: self.limits.max_payload_bytes,
            resource_policy: self.resource_policy,
            ..DecodeOptions::default()
        };
        decode_contract(&schema, &preview, options).map_err(PageError::ResultContract)?;
        let mut arguments = request.clone();
        arguments
            .as_object_mut()
            .expect("validated request")
            .remove("cursor");
        let binding: [u8;32] = Sha256::digest(canonical(&json!({
            "operation":stem,"arguments":arguments,"metadata":metadata,
            "catalog":plan.digest,"ordering":"computwin-canonical-identity-or-ledger-v1",
            "limits":[self.limits.default_page_size,self.limits.max_page_size,self.limits.max_payload_bytes],"resource_policy":self.resource_policy,
            "transport_bytes":self.transport_bytes
        })).as_bytes()).into();
        let offset = match request.get("cursor") {
            Some(value) => self.signer.open(
                value.as_str().expect("validated cursor"),
                &binding,
                plan.len(),
            )?,
            None => 0,
        };
        metadata["total_count"] = json!(plan.len());
        let base = encode(&metadata, self.operative_bytes(), &cancel)?.len();
        if plan.is_empty() {
            return self.finish(metadata, &schema, options, &cancel);
        }
        let mut rows = Vec::new();
        let mut row_bytes = 0usize;
        let mut best = 0usize;
        for key in plan.keys.iter().skip(offset).take(size) {
            checkpoint(&cancel)?;
            let projected = project(key);
            checkpoint(&cancel)?;
            let item = match projected {
                Err(PageError::Projection(ProjectionError::RecordLimit))
                | Err(PageError::ResultTooLarge) => break,
                other => other?,
            };
            if plan.operation.key(&item)? != *key {
                return Err(PageError::RecordIdentity);
            }
            let raw = match encode(&item, self.operative_bytes(), &cancel) {
                Err(PageError::ResultTooLarge) => break,
                other => other?,
            };
            row_bytes = row_bytes
                .checked_add(raw.len())
                .ok_or(PageError::ResultTooLarge)?;
            let count = rows.len() + 1;
            let terminal_bytes = base
                .checked_add(row_bytes)
                .and_then(|n| n.checked_add(count - 1))
                .and_then(|n| n.checked_add(count.to_string().len() - 1))
                .ok_or(PageError::ResultTooLarge)?;
            if self
                .operative_bytes()
                .is_some_and(|bound| terminal_bytes > bound)
            {
                break;
            }
            rows.push(item);
            let extra = if offset + count < plan.len() {
                cursor::ENCODED_LEN + 2 - 4
            } else {
                0
            };
            let with_cursor = terminal_bytes
                .checked_add(extra)
                .ok_or(PageError::ResultTooLarge)?;
            if self
                .operative_bytes()
                .is_none_or(|bound| with_cursor <= bound)
            {
                best = count;
            }
            // A terminal page drops its cursor. Continue through an intermediate
            // prefix which needs a cursor but is too large: the final page can
            // still fit. The cursor-free size above is monotonically increasing.
        }
        if best == 0 {
            return Err(PageError::ResultTooLarge);
        }
        rows.truncate(best);
        let next = offset + best;
        metadata["items"] = Value::Array(rows);
        metadata["returned_count"] = json!(best);
        metadata["next_cursor"] = if next < plan.len() {
            json!(self.signer.seal(next, &binding))
        } else {
            Value::Null
        };
        self.finish(metadata, &schema, options, &cancel)
    }

    /// The byte bound that actually shapes pages: the configured allowance when
    /// enforced, composed with any hard transport ceiling under every policy.
    fn operative_bytes(&self) -> Option<usize> {
        match (
            self.resource_policy
                .allowance(self.limits.max_payload_bytes),
            self.transport_bytes,
        ) {
            (Some(allowance), Some(transport)) => Some(allowance.min(transport)),
            (allowance, transport) => allowance.or(transport),
        }
    }

    fn finish(
        &self,
        value: Value,
        schema: &str,
        options: DecodeOptions<'_>,
        cancel: &Cancellation,
    ) -> Result<EncodedPage, PageError> {
        EncodedReply::encode(value, schema, options, cancel)
    }
}

/// One row of an address-ordered walk: the projected record and the opaque position after it.
pub struct WalkRow {
    /// The projected record.
    pub item: Value,
    /// The position that resumes after this row (an address), sealed into the next cursor.
    pub resume: Vec<u8>,
}

impl Pager {
    /// Assemble a page of an ordered walk that is resumed by position, not by offset
    /// (RT-ARCH-1040): `fetch(resume, n)` returns at most `n` rows after `resume` (from the start
    /// for `None`). The cursor seals the position of the last row given, so resuming costs what
    /// the walk costs to reach it, never the rows before it. `catalog` names the walked model and
    /// is bound into every cursor with the request and metadata. `total` is the exact count when
    /// the caller has it.
    #[allow(clippy::too_many_arguments)]
    pub fn page_walk(
        &self,
        operation: PageOperation,
        request: PageRequest<'_>,
        mut metadata: Value,
        catalog: [u8; 32],
        total: Option<u64>,
        cancel: Cancellation,
        mut fetch: impl FnMut(Option<&[u8]>, usize) -> Result<Vec<WalkRow>, PageError>,
    ) -> Result<EncodedPage, PageError> {
        checkpoint(&cancel)?;
        if operation != request.operation() {
            return Err(PageError::OperationMismatch);
        }
        let request = request.value();
        let stem = operation.stem();
        validate_contract(
            &format!("{BASE}{stem}.request.schema.json"),
            &request,
            DecodeOptions::default(),
        )?;
        let size = request
            .get("page_size")
            .and_then(Value::as_u64)
            .map(|n| usize::try_from(n).map_err(|_| PageError::InvalidPageSize))
            .transpose()?
            .unwrap_or(self.limits.default_page_size);
        if size > self.limits.max_page_size {
            return Err(PageError::InvalidPageSize);
        }
        let fields = metadata.as_object_mut().ok_or(PageError::InvalidMetadata)?;
        for key in [
            "contract_version",
            "status",
            "items",
            "returned_count",
            "next_cursor",
            "total_count",
        ] {
            if fields.contains_key(key) {
                return Err(PageError::InvalidMetadata);
            }
        }
        fields.insert(
            "contract_version".into(),
            json!(crate::contract::CONTRACT_VERSION),
        );
        fields.insert("status".into(), json!("ok"));
        fields.insert("items".into(), json!([]));
        fields.insert("returned_count".into(), json!(0));
        fields.insert("next_cursor".into(), Value::Null);
        let schema = format!("{BASE}{stem}.response.schema.json");
        let preview = encode(&metadata, self.operative_bytes(), &cancel)?;
        let options = DecodeOptions {
            request: Some(&request),
            max_bytes: self.limits.max_payload_bytes,
            resource_policy: self.resource_policy,
            ..DecodeOptions::default()
        };
        decode_contract(&schema, &preview, options).map_err(PageError::ResultContract)?;
        let mut arguments = request.clone();
        arguments
            .as_object_mut()
            .expect("validated request")
            .remove("cursor");
        let binding: [u8; 32] = Sha256::digest(
            canonical(&json!({
                "operation":stem,"arguments":arguments,"metadata":metadata,
                "catalog":catalog.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                "ordering":"computwin-address-walk-v1",
                "limits":[self.limits.default_page_size,self.limits.max_page_size,self.limits.max_payload_bytes],"resource_policy":self.resource_policy,
                "transport_bytes":self.transport_bytes
            }))
            .as_bytes(),
        )
        .into();
        let resume = match request.get("cursor") {
            Some(value) => Some(
                self.signer
                    .open_payload(value.as_str().expect("validated cursor"), &binding)?,
            ),
            None => None,
        };
        if let Some(total) = total {
            metadata["total_count"] = json!(total);
        }
        let base = encode(&metadata, self.operative_bytes(), &cancel)?.len();
        // One row more than the page, to know whether the walk goes on.
        let fetched = fetch(resume.as_deref(), size + 1)?;
        if fetched.is_empty() {
            return self.finish(metadata, &schema, options, &cancel);
        }
        let has_more_after = |count: usize| count < fetched.len();
        let mut rows = Vec::new();
        let mut row_bytes = 0usize;
        let mut best = 0usize;
        for row in fetched.iter().take(size) {
            checkpoint(&cancel)?;
            operation.key(&row.item)?;
            let raw = match encode(&row.item, self.operative_bytes(), &cancel) {
                Err(PageError::ResultTooLarge) => break,
                other => other?,
            };
            row_bytes = row_bytes
                .checked_add(raw.len())
                .ok_or(PageError::ResultTooLarge)?;
            let count = rows.len() + 1;
            let terminal_bytes = base
                .checked_add(row_bytes)
                .and_then(|n| n.checked_add(count - 1))
                .and_then(|n| n.checked_add(count.to_string().len() - 1))
                .ok_or(PageError::ResultTooLarge)?;
            if self
                .operative_bytes()
                .is_some_and(|bound| terminal_bytes > bound)
            {
                break;
            }
            rows.push(row.item.clone());
            let extra = if has_more_after(count) {
                cursor::PAYLOAD_PREFIX.len() + 2 * (32 + row.resume.len() + 32) + 2 - 4
            } else {
                0
            };
            let with_cursor = terminal_bytes
                .checked_add(extra)
                .ok_or(PageError::ResultTooLarge)?;
            if self
                .operative_bytes()
                .is_none_or(|bound| with_cursor <= bound)
            {
                best = count;
            }
        }
        if best == 0 {
            return Err(PageError::ResultTooLarge);
        }
        rows.truncate(best);
        metadata["items"] = Value::Array(rows);
        metadata["returned_count"] = json!(best);
        metadata["next_cursor"] = if has_more_after(best) {
            json!(self
                .signer
                .seal_payload(&fetched[best - 1].resume, &binding))
        } else {
            Value::Null
        };
        self.finish(metadata, &schema, options, &cancel)
    }
}

fn encode(value: &Value, limit: Option<usize>, cancel: &Cancellation) -> Result<String, PageError> {
    struct Bounded<'a> {
        bytes: Vec<u8>,
        limit: Option<usize>,
        cancel: &'a Cancellation,
        failure: Option<PageError>,
    }
    impl Write for Bounded<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.cancel.is_cancelled() {
                self.failure = Some(PageError::Cancelled);
            } else if self
                .bytes
                .len()
                .checked_add(bytes.len())
                .is_none_or(|n| self.limit.is_some_and(|limit| n > limit))
            {
                self.failure = Some(PageError::ResultTooLarge);
            }
            if self.failure.is_some() {
                return Err(io::Error::other("bounded page encoding failed"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    checkpoint(cancel)?;
    let mut writer = Bounded {
        bytes: Vec::new(),
        limit,
        cancel,
        failure: None,
    };
    let result = serde_json::to_writer(&mut writer, value);
    if let Some(error) = writer.failure {
        return Err(error);
    }
    result?;
    Ok(String::from_utf8(writer.bytes).expect("JSON emits UTF-8"))
}

/// The validated structured value and its exact bounded JSON serialization.
#[derive(Debug)]
pub struct EncodedReply {
    raw: String,
    value: Value,
}
impl EncodedReply {
    /// Shared full-envelope boundary for paged and single-result native replies.
    pub(crate) fn encode(
        value: Value,
        schema: &str,
        options: DecodeOptions<'_>,
        cancel: &Cancellation,
    ) -> Result<Self, PageError> {
        let raw = encode(
            &value,
            options.resource_policy.allowance(options.max_bytes),
            cancel,
        )?;
        let value = decode_contract(schema, &raw, options).map_err(PageError::ResultContract)?;
        checkpoint(cancel)?;
        Ok(Self { raw, value })
    }
    /// Serialized bytes counted against the configured payload limit.
    pub fn json(&self) -> &str {
        &self.raw
    }
    /// Structured result to pass to a protocol adapter without mutation.
    pub fn value(&self) -> &Value {
        &self.value
    }
}

/// Existing name for an encoded paginated reply.
pub type EncodedPage = EncodedReply;
