//! `Change` (the commit) and `ObservedCommit`, plus apply/capture.

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use fabric_reconcile::delta::StructuralDelta;
use fabric_reconcile::term_delta::{empty_model, structural_delta_of_terms};
use fabric_reconcile::ObservedTopology;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::canonical::{
    canonical_observed_bytes, decode_canonical_link_rows, decode_desired_snapshot, observed_id,
    state_bytes_id, state_id, DesiredSnapshot, PreparedDesiredSnapshot,
    EMPTY_DESIRED_SNAPSHOT_BYTES,
};
use super::store::TimelineStore;

/// The `kind` of a desired change row (RT-ARCH-762).
pub const CHANGE_KIND: &str = "change-v1";

/// An authored transition between two desired state blobs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub kind: String, // always CHANGE_KIND
    pub id: String,
    pub parent: Option<String>,
    pub message: String,
    #[serde(default)]
    pub scope: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub base_state: String,
    pub result_state: String,
    pub expected_delta: ExpectedDeltaRef,
}

/// A change's expected structural delta: the structural-delta-v1 blob that
/// holds the link lists, and their lengths. [`load_expected_delta`] reads the
/// blob and checks it against the counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedDeltaRef {
    pub blob: String,
    pub links_added: usize,
    pub links_removed: usize,
    pub links_changed: usize,
}

impl ExpectedDeltaRef {
    fn new(blob: String, delta: &StructuralDelta) -> Self {
        Self {
            blob,
            links_added: delta.added_count(),
            links_removed: delta.removed_count(),
            links_changed: delta.changed_count(),
        }
    }

    /// Whether the change has no cable-level delta.
    pub fn is_empty(&self) -> bool {
        self.links_added == 0 && self.links_removed == 0 && self.links_changed == 0
    }
}

/// A change with its expected delta expanded, for inspection output
/// (`change log --format json`, `change show`). Field order is the row's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangeView {
    pub kind: String,
    pub id: String,
    pub parent: Option<String>,
    pub message: String,
    pub scope: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub base_state: String,
    pub result_state: String,
    pub expected_delta: StructuralDelta,
}

/// An observed reality snapshot commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedCommit {
    pub kind: String, // always "observed"
    pub id: String,
    pub parent: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub source: String,
    pub state: String,
}

/// A resolved timeline reference.
#[derive(Debug, Clone)]
pub enum TimelineRef {
    Change(Change),
    Observed(ObservedCommit),
}

#[derive(Debug, Clone)]
enum TimelineIndexEntry {
    Change(Change),
    Observed(ObservedCommit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimelineEntryKind {
    Change,
    Observed,
}

impl std::fmt::Display for TimelineEntryKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Change => formatter.write_str("change"),
            Self::Observed => formatter.write_str("observed"),
        }
    }
}

impl TimelineIndexEntry {
    fn id(&self) -> &str {
        match self {
            Self::Change(change) => &change.id,
            Self::Observed(observed) => &observed.id,
        }
    }

    fn parent(&self) -> Option<&str> {
        match self {
            Self::Change(change) => change.parent.as_deref(),
            Self::Observed(observed) => observed.parent.as_deref(),
        }
    }

    fn kind(&self) -> TimelineEntryKind {
        match self {
            Self::Change(_) => TimelineEntryKind::Change,
            Self::Observed(_) => TimelineEntryKind::Observed,
        }
    }
}

/// A blob id the store can verify: exactly 64 lowercase hex digits, the form
/// `TimelineStore` hashes to. Checked at parse time, so a malformed id is
/// rejected without reading any blob.
fn is_content_hash(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn load_index_entries(store: &TimelineStore) -> Result<Vec<TimelineIndexEntry>> {
    let mut entries = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for (line_index, line) in store.index_lines()?.into_iter().enumerate() {
        let line_number = line_index + 1;
        let value: serde_json::Value = serde_json::from_str(&line)
            .with_context(|| format!("decode timeline index line {line_number}"))?;
        let kind = value
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| anyhow!("timeline index line {line_number} has no string `kind`"))?;
        let entry = match kind {
            CHANGE_KIND => {
                TimelineIndexEntry::Change(serde_json::from_value(value).with_context(|| {
                    format!("decode change at timeline index line {line_number}")
                })?)
            }
            "observed" => {
                TimelineIndexEntry::Observed(serde_json::from_value(value).with_context(|| {
                    format!("decode observed commit at timeline index line {line_number}")
                })?)
            }
            other => {
                return Err(anyhow!(
                    "timeline index line {line_number}: {}",
                    fabric_model::format_id::unsupported_format(
                        "timeline index row",
                        other,
                        &format!("{CHANGE_KIND} or observed"),
                    )
                ))
            }
        };
        if entry.id().is_empty() {
            return Err(anyhow!("timeline index line {line_number} has an empty id"));
        }
        let blob_fields: &[(&str, &str)] = match &entry {
            TimelineIndexEntry::Change(change) => &[
                ("base_state", &change.base_state),
                ("result_state", &change.result_state),
                ("expected_delta.blob", &change.expected_delta.blob),
            ],
            TimelineIndexEntry::Observed(observed) => &[("state", &observed.state)],
        };
        for (field, id) in blob_fields {
            if !is_content_hash(id) {
                return Err(anyhow!(
                    "timeline index line {line_number} field `{field}` is not a sha256 content hash"
                ));
            }
        }
        if !ids.insert(entry.id().to_string()) {
            return Err(anyhow!(
                "timeline index line {line_number} duplicates id `{}`",
                entry.id()
            ));
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// Validate the structure of the append-only index and every ref before an
/// append may write a blob, index row, or ref, and return the parsed entries
/// with the current `head` ref. Every row parses strictly with unique ids and
/// well-formed blob ids; parents point backward to the same commit kind; refs
/// use exact ids and the two HEAD refs (and `baseline`) have fixed kinds.
///
/// This checks structure only. Payloads are admitted when they are appended
/// (and every desired append re-verifies HEAD's result blob through
/// `put_blob`), and they are hash-verified and decoded by the operations that
/// read them (revert, delta, change show, the HEAD snapshot). History is not
/// re-decoded per operation (RT-ARCH-762).
fn validated_index(
    store: &TimelineStore,
    head: &str,
    expected_kind: TimelineEntryKind,
) -> Result<(Vec<TimelineIndexEntry>, Option<String>)> {
    let entries = load_index_entries(store)?;
    let mut prior = std::collections::HashMap::<String, TimelineEntryKind>::new();
    for (line_index, entry) in entries.iter().enumerate() {
        if let Some(parent) = entry.parent() {
            let parent_kind = prior.get(parent).copied().ok_or_else(|| {
                anyhow!(
                    "timeline index line {} entry `{}` has unknown or forward parent `{parent}`",
                    line_index + 1,
                    entry.id()
                )
            })?;
            if parent_kind != entry.kind() {
                return Err(anyhow!(
                    "timeline index line {} {} entry `{}` has cross-kind {} parent `{parent}`",
                    line_index + 1,
                    entry.kind(),
                    entry.id(),
                    parent_kind
                ));
            }
        }
        prior.insert(entry.id().to_string(), entry.kind());
    }

    let refs = store.refs()?;
    for (name, id) in &refs {
        let kind = prior
            .get(id)
            .copied()
            .ok_or_else(|| anyhow!("timeline ref `{name}` points to unknown exact id `{id}`"))?;
        let required = match name.as_str() {
            "HEAD-desired" | "baseline" => Some(TimelineEntryKind::Change),
            "HEAD-observed" => Some(TimelineEntryKind::Observed),
            _ => None,
        };
        if let Some(required) = required {
            if required != kind {
                return Err(anyhow!(
                    "timeline ref `{name}` requires a {required} entry but points to {kind} id `{id}`"
                ));
            }
        }
    }

    let parent = refs.get(head).cloned();
    if let Some(parent_id) = parent.as_deref() {
        let kind = prior.get(parent_id).copied().ok_or_else(|| {
            anyhow!("timeline ref `{head}` points to unknown exact id `{parent_id}`")
        })?;
        if kind != expected_kind {
            return Err(anyhow!(
                "timeline ref `{head}` requires a {expected_kind} entry but points to {kind} id `{parent_id}`"
            ));
        }
    }
    Ok((entries, parent))
}

fn find_change<'a>(entries: &'a [TimelineIndexEntry], id: &str) -> Option<&'a Change> {
    entries.iter().find_map(|entry| match entry {
        TimelineIndexEntry::Change(change) if change.id == id => Some(change),
        _ => None,
    })
}

fn changes_of(entries: Vec<TimelineIndexEntry>) -> Vec<Change> {
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            TimelineIndexEntry::Change(change) => Some(change),
            TimelineIndexEntry::Observed(_) => None,
        })
        .collect()
}

/// Validate that the existing timeline can accept a desired-state change
/// without writing any blob, index row, or ref.
pub fn validate_desired_append(store: &TimelineStore) -> Result<()> {
    validated_index(store, "HEAD-desired", TimelineEntryKind::Change).map(drop)
}

/// Require the current complete state to match the captured desired HEAD.
/// A directly edited workspace must use explicit capture before an ordinary
/// design/change/revert can replace it; silently skipping that transition would
/// make the history's parent and base describe different models.
pub fn validate_desired_base(
    store: &TimelineStore,
    base: Option<&crate::DesiredState>,
) -> Result<()> {
    let base_id = match base {
        Some(base) => state_id(base)?,
        None => state_bytes_id(EMPTY_DESIRED_SNAPSHOT_BYTES),
    };
    validated_complete_append_parent(store, &base_id).map(drop)
}

fn validated_complete_append_parent(
    store: &TimelineStore,
    base_id: &str,
) -> Result<Option<String>> {
    let (entries, parent) = validated_index(store, "HEAD-desired", TimelineEntryKind::Change)?;
    if let Some(id) = &parent {
        let head = find_change(&entries, id).context("desired HEAD is missing")?;
        anyhow::ensure!(base_id == head.result_state,
            "current desired state diverges from HEAD-desired; run capture to record the edit before design/change/revert (legacy V1 cable-only history cannot prove a complete base)");
    }
    Ok(parent)
}

/// Validate that the existing timeline can accept an observed-state commit
/// without writing any blob, index row, or ref.
pub fn validate_observed_append(store: &TimelineStore) -> Result<()> {
    validated_index(store, "HEAD-observed", TimelineEntryKind::Observed).map(drop)
}

fn unique_change_by_id_or_prefix<'a>(
    changes: &'a [Change],
    query: &str,
) -> Result<Option<&'a Change>> {
    if query.is_empty() {
        return Err(anyhow!("change id prefix must not be empty"));
    }
    if let Some(exact) = changes.iter().find(|change| change.id == query) {
        return Ok(Some(exact));
    }
    let mut matches = changes.iter().filter(|change| change.id.starts_with(query));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(anyhow!("ambiguous change id prefix: {query}"));
    }
    Ok(first)
}

fn unique_entry_by_id_or_prefix(
    entries: &[TimelineIndexEntry],
    query: &str,
) -> Result<Option<TimelineRef>> {
    if query.is_empty() {
        return Err(anyhow!("timeline ref prefix must not be empty"));
    }
    if let Some(exact) = entries.iter().find(|entry| entry.id() == query) {
        return Ok(Some(match exact {
            TimelineIndexEntry::Change(change) => TimelineRef::Change(change.clone()),
            TimelineIndexEntry::Observed(observed) => TimelineRef::Observed(observed.clone()),
        }));
    }
    let mut matches = entries.iter().filter(|entry| entry.id().starts_with(query));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(anyhow!("ambiguous timeline ref prefix: {query}"));
    }
    Ok(first.map(|entry| match entry {
        TimelineIndexEntry::Change(change) => TimelineRef::Change(change.clone()),
        TimelineIndexEntry::Observed(observed) => TimelineRef::Observed(observed.clone()),
    }))
}

fn change_id(
    parent: &Option<String>,
    message: &str,
    scope: &Option<String>,
    base: &str,
    result: &str,
    ts: &DateTime<Utc>,
) -> String {
    let mut h = Sha256::new();
    h.update(parent.clone().unwrap_or_default());
    h.update([0]);
    h.update(message);
    h.update([0]);
    h.update(scope.clone().unwrap_or_default());
    h.update([0]);
    h.update(base);
    h.update([0]);
    h.update(result);
    h.update([0]);
    h.update(ts.to_rfc3339());
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

/// Write a change's expected delta blob and its change-v1 row, then move
/// HEAD-desired. The caller has validated the index, admitted both states
/// and encoded `delta_bytes` from `delta` before its first write.
#[allow(clippy::too_many_arguments)]
fn append_change(
    store: &TimelineStore,
    parent: Option<String>,
    message: String,
    scope: Option<String>,
    base_id: String,
    result_id: String,
    delta_bytes: &[u8],
    delta: &StructuralDelta,
) -> Result<Change> {
    let delta_id = super::canonical::state_bytes_id(delta_bytes);
    store.put_blob(&delta_id, delta_bytes)?;
    let timestamp = Utc::now();
    let id = change_id(&parent, &message, &scope, &base_id, &result_id, &timestamp);
    let change = Change {
        kind: CHANGE_KIND.into(),
        id: id.clone(),
        parent,
        message,
        scope,
        timestamp,
        base_state: base_id,
        result_state: result_id,
        expected_delta: ExpectedDeltaRef::new(delta_id, delta),
    };
    store.append_index(&serde_json::to_string(&change)?)?;
    store.set_ref("HEAD-desired", &id)?;
    Ok(change)
}

/// The expected delta of `change`, read from its hash-verified
/// structural-delta-v1 blob and checked against the row's counts.
pub fn load_expected_delta(store: &TimelineStore, change: &Change) -> Result<StructuralDelta> {
    let reference = &change.expected_delta;
    let bytes = store
        .get_blob(&reference.blob)
        .with_context(|| format!("read expected delta of change `{}`", change.id))?;
    let delta = super::canonical::decode_delta_blob(&bytes)
        .with_context(|| format!("decode expected delta of change `{}`", change.id))?;
    let actual = ExpectedDeltaRef::new(reference.blob.clone(), &delta);
    anyhow::ensure!(
        actual == *reference,
        "expected delta of change `{}` does not match its row counts: the blob has +{} -{} ~{}, \
         the row says +{} -{} ~{}",
        change.id,
        actual.links_added,
        actual.links_removed,
        actual.links_changed,
        reference.links_added,
        reference.links_removed,
        reference.links_changed
    );
    Ok(delta)
}

/// `change` with its expected delta expanded, for inspection output.
pub fn change_view(store: &TimelineStore, change: &Change) -> Result<ChangeView> {
    Ok(ChangeView {
        expected_delta: load_expected_delta(store, change)?,
        kind: change.kind.clone(),
        id: change.id.clone(),
        parent: change.parent.clone(),
        message: change.message.clone(),
        scope: change.scope.clone(),
        timestamp: change.timestamp,
        base_state: change.base_state.clone(),
        result_state: change.result_state.clone(),
    })
}

/// Append a complete desired state; facts-only and producer-metadata changes
/// retain their own revision even when the external cable projection is empty.
pub fn apply_state_change(
    store: &TimelineStore,
    new_desired: &crate::DesiredState,
    message: &str,
    scope: Option<String>,
    base_desired: Option<&crate::DesiredState>,
) -> Result<Change> {
    let base = base_desired.map(PreparedDesiredSnapshot::new).transpose()?;
    let result = PreparedDesiredSnapshot::new(new_desired)?;
    apply_prepared_change(store, base.as_ref(), &result, message, scope)
}

/// `apply_state_change` for a caller that already holds both states'
/// `canonical_state_bytes`. Both are still decoded and checked here.
pub fn apply_encoded_state_change(
    store: &TimelineStore,
    base: &crate::DesiredState,
    base_bytes: &[u8],
    new_desired: &crate::DesiredState,
    result_bytes: &[u8],
    message: &str,
    scope: Option<String>,
) -> Result<Change> {
    decode_canonical_link_rows(base_bytes)?;
    decode_canonical_link_rows(result_bytes)?;
    append_checked_state_change(store, base_bytes, result_bytes, message, scope, || {
        state_delta(base, new_desired)
    })
}

/// The structural delta between two desired states: the link keys of two flat states, the runs of
/// Structural delta between two term models (RT-ARCH-1036).
pub fn state_delta(
    base: &crate::DesiredState,
    new: &crate::DesiredState,
) -> Result<StructuralDelta> {
    let (crate::DesiredState::TermModel(a), crate::DesiredState::TermModel(b)) = (base, new);
    Ok(structural_delta_of_terms(
        &a.facts().model,
        &b.facts().model,
    ))
}

fn initial_state_delta(result: &crate::DesiredState) -> Result<StructuralDelta> {
    let crate::DesiredState::TermModel(model) = result;
    Ok(structural_delta_of_terms(
        &empty_model(),
        &model.facts().model,
    ))
}

// Callers check base/result rows before this tail.
fn append_checked_state_change(
    store: &TimelineStore,
    base_bytes: &[u8],
    result_bytes: &[u8],
    message: &str,
    scope: Option<String>,
    delta: impl FnOnce() -> Result<StructuralDelta>,
) -> Result<Change> {
    let base_id = state_bytes_id(base_bytes);
    let result_id = state_bytes_id(result_bytes);
    let parent = validated_complete_append_parent(store, &base_id)?;
    anyhow::ensure!(
        base_id != result_id,
        "no desired-state change: result is identical to base"
    );
    // Encode the delta before the first write, so no failure leaves a blob.
    let delta = delta()?;
    let delta_bytes = super::canonical::canonical_delta_bytes(&delta)?;
    store.put_blob(&base_id, base_bytes)?;
    store.put_blob(&result_id, result_bytes)?;
    append_change(
        store,
        parent,
        message.into(),
        scope,
        base_id,
        result_id,
        &delta_bytes,
        &delta,
    )
}

/// Append an exact proposed payload that was admitted before workspace creation.
pub fn apply_prepared_state_change(
    store: &TimelineStore,
    base: &crate::DesiredState,
    base_bytes: &[u8],
    prepared: PreparedDesiredSnapshot<'_>,
    message: &str,
    scope: Option<String>,
) -> Result<Change> {
    decode_canonical_link_rows(base_bytes)?;
    prepared.link_rows()?;
    append_checked_state_change(store, base_bytes, prepared.bytes(), message, scope, || {
        state_delta(base, prepared.state())
    })
}

/// Append a change from one prepared state to another. Each preparation decoded its bytes unless
/// its state carried the proof that a decode already validated them, so nothing is decoded here
/// again; the caller keeps both preparations (the result's document is what it writes next).
pub fn apply_prepared_states(
    store: &TimelineStore,
    base: &PreparedDesiredSnapshot<'_>,
    result: &PreparedDesiredSnapshot<'_>,
    message: &str,
    scope: Option<String>,
) -> Result<Change> {
    apply_prepared_change(store, Some(base), result, message, scope)
}

/// Append a prepared change. A missing base uses the historical vacant workspace blob.
pub fn apply_prepared_change(
    store: &TimelineStore,
    base: Option<&PreparedDesiredSnapshot<'_>>,
    result: &PreparedDesiredSnapshot<'_>,
    message: &str,
    scope: Option<String>,
) -> Result<Change> {
    if let Some(base) = base {
        base.link_rows()?;
    }
    result.link_rows()?;
    append_checked_state_change(
        store,
        base.map_or(EMPTY_DESIRED_SNAPSHOT_BYTES, PreparedDesiredSnapshot::bytes),
        result.bytes(),
        message,
        scope,
        || match base {
            Some(base) => state_delta(base.state(), result.state()),
            None => initial_state_delta(result.state()),
        },
    )
}

/// Resolve and validate the full restoration payload before any workspace write.
/// Returns `None` when reverting a genesis change back to the empty desired state.
pub fn revert_target_snapshot(
    store: &TimelineStore,
    target_id: &str,
) -> Result<Option<DesiredSnapshot>> {
    let (entries, _) = validated_index(store, "HEAD-desired", TimelineEntryKind::Change)?;
    let changes = changes_of(entries);
    let target = unique_change_by_id_or_prefix(&changes, target_id)?
        .ok_or_else(|| anyhow!("unknown change id: {target_id}"))?;
    let blob = store.get_blob(&target.base_state)?;
    if blob == EMPTY_DESIRED_SNAPSHOT_BYTES {
        return Ok(None);
    }
    Ok(Some(decode_desired_snapshot(&blob)?))
}

/// Capture an observed snapshot as a commit; advances `HEAD-observed`.
pub fn capture_observed(
    store: &TimelineStore,
    observed: &ObservedTopology,
    source: &str,
) -> Result<ObservedCommit> {
    let state_id = observed_id(observed);
    let state_bytes = canonical_observed_bytes(observed);
    decode_canonical_link_rows(&state_bytes).context("validate encoded observed timeline state")?;
    let (_, parent) = validated_index(store, "HEAD-observed", TimelineEntryKind::Observed)?;
    store.put_blob(&state_id, &state_bytes)?;
    let ts = Utc::now();
    let mut h = Sha256::new();
    h.update(parent.clone().unwrap_or_default());
    h.update([0]);
    h.update(&state_id);
    h.update([0]);
    h.update(ts.to_rfc3339());
    let id: String = h.finalize().iter().map(|b| format!("{:02x}", b)).collect();
    let commit = ObservedCommit {
        kind: "observed".into(),
        id: id.clone(),
        parent,
        timestamp: ts,
        source: source.to_string(),
        state: state_id,
    };
    store.append_index(&serde_json::to_string(&commit)?)?;
    store.set_ref("HEAD-observed", &id)?;
    Ok(commit)
}

/// Load all changes (oldest first) from the index.
pub fn load_changes(store: &TimelineStore) -> Result<Vec<Change>> {
    Ok(changes_of(load_index_entries(store)?))
}

/// Load all observed commits (oldest first).
pub fn load_observed(store: &TimelineStore) -> Result<Vec<ObservedCommit>> {
    Ok(load_index_entries(store)?
        .into_iter()
        .filter_map(|entry| match entry {
            TimelineIndexEntry::Observed(observed) => Some(observed),
            TimelineIndexEntry::Change(_) => None,
        })
        .collect())
}

/// Author the inverse of an existing change: its `base_state` becomes the new
/// `result_state`. Advances `HEAD-desired`. Unknown id is an error.
pub fn revert_change(store: &TimelineStore, target_id: &str) -> Result<Change> {
    let (entries, parent) = validated_index(store, "HEAD-desired", TimelineEntryKind::Change)?;
    let changes = changes_of(entries);
    let target = unique_change_by_id_or_prefix(&changes, target_id)?
        .ok_or_else(|| anyhow!("unknown change id: {target_id}"))?
        .clone();

    let current = parent
        .as_ref()
        .and_then(|id| changes.iter().find(|c| &c.id == id))
        .context("revert requires an existing desired HEAD")?;
    let current_bytes = store.get_blob(&current.result_state)?;
    let target_bytes = store.get_blob(&target.base_state)?;
    // Revert is a production mutation, so both sides must decode as complete states
    // (or the vacant empty-workspace base when reverting genesis or from empty).
    if current_bytes != EMPTY_DESIRED_SNAPSHOT_BYTES {
        decode_desired_snapshot(&current_bytes)?;
    }
    if target_bytes != EMPTY_DESIRED_SNAPSHOT_BYTES {
        decode_desired_snapshot(&target_bytes)?;
    }
    let inverse = structural_from_canonical(&current_bytes, &target_bytes)?;
    let delta_bytes = super::canonical::canonical_delta_bytes(&inverse)?;
    let message = format!(
        "Revert \"{}\" ({})",
        target.message,
        &target.id[..12.min(target.id.len())]
    );
    append_change(
        store,
        parent,
        message,
        None,
        current.result_state.clone(),
        target.base_state.clone(),
        &delta_bytes,
        &inverse,
    )
}

/// Resolve a ref string to a timeline node.
/// Supports: full/short hash, `HEAD-desired`, `HEAD-observed`, `baseline`,
/// and `<ref>~N` (N commits back along the resolved ref's own chain).
pub fn resolve_ref(store: &TimelineStore, r: &str) -> Result<TimelineRef> {
    let (base, back) = match r.split_once('~') {
        Some((b, n)) if !n.is_empty() && !n.contains('~') => (
            b,
            n.parse::<usize>()
                .with_context(|| format!("invalid relative depth in ref `{r}`"))?,
        ),
        Some(_) => return Err(anyhow!("invalid relative depth in ref `{r}`")),
        None => (r, 0),
    };
    let refs = store.refs()?;
    let id = refs.get(base).cloned().unwrap_or_else(|| base.to_string());
    let entries = load_index_entries(store)?;
    let mut current =
        unique_entry_by_id_or_prefix(&entries, &id)?.ok_or_else(|| anyhow!("unknown ref: {r}"))?;
    for _ in 0..back {
        let parent = match &current {
            TimelineRef::Change(change) => change.parent.as_deref(),
            TimelineRef::Observed(observed) => observed.parent.as_deref(),
        }
        .ok_or_else(|| anyhow!("ref {r} walks past the root"))?;
        let next = entries
            .iter()
            .find(|entry| entry.id() == parent)
            .ok_or_else(|| anyhow!("ref {r} has dangling parent `{parent}`"))?;
        current = match (&current, next) {
            (TimelineRef::Change(_), TimelineIndexEntry::Change(change)) => {
                TimelineRef::Change(change.clone())
            }
            (TimelineRef::Observed(_), TimelineIndexEntry::Observed(observed)) => {
                TimelineRef::Observed(observed.clone())
            }
            _ => return Err(anyhow!("ref {r} crosses timeline kinds at `{parent}`")),
        };
    }
    Ok(current)
}

/// Return the raw canonical bytes for the state blob referenced by a resolved ref.
pub fn state_bytes(store: &TimelineStore, r: &TimelineRef) -> Result<Vec<u8>> {
    match r {
        TimelineRef::Change(c) => store.get_blob(&c.result_state),
        TimelineRef::Observed(o) => store.get_blob(&o.state),
    }
}

/// Decode the desired snapshot referenced by `HEAD-desired` through the
/// workspace-owned timeline codec.
///
/// A missing ref means the timeline has no desired history yet. A dangling
/// ref, missing blob, malformed blob, or unknown codec value is an error; none
/// of those cases may be treated as an empty base.
pub fn head_desired_snapshot(store: &TimelineStore) -> Result<Option<DesiredSnapshot>> {
    let refs = store.refs()?;
    let Some(head_id) = refs.get("HEAD-desired") else {
        return Ok(None);
    };
    let change = load_changes(store)?
        .into_iter()
        .find(|change| change.id == *head_id)
        .ok_or_else(|| anyhow!("HEAD-desired points to unknown change `{head_id}`"))?;
    let bytes = store
        .get_blob(&change.result_state)
        .with_context(|| format!("read desired timeline state `{}`", change.result_state))?;
    if bytes == EMPTY_DESIRED_SNAPSHOT_BYTES {
        return Ok(None);
    }
    let snapshot = decode_desired_snapshot(&bytes)
        .with_context(|| format!("decode desired timeline state `{}`", change.result_state))?;
    Ok(Some(snapshot))
}

/// Compute a `StructuralDelta` from two strictly decoded canonical blobs.
///
/// Desired and observed attributes are only comparable within the same codec
/// kind. Cross-kind comparison reports exact connectivity additions/removals.
/// Malformed bytes are errors and cannot become an empty/default topology.
pub fn structural_from_canonical(from: &[u8], to: &[u8]) -> Result<StructuralDelta> {
    // Desired states in the form of term models are compared by their terms (RT-ARCH-1036).
    let header = format!("{}\n", super::canonical::DESIRED_HEADER);
    let desired = |bytes: &[u8]| bytes.starts_with(header.as_bytes());
    if desired(from) || desired(to) {
        anyhow::ensure!(
            desired(from) && desired(to),
            "a term model's links are compared with an observation by `plan`, not by `delta`"
        );
        let decode = |bytes: &[u8], label: &str| -> Result<Option<crate::DesiredState>> {
            if bytes == EMPTY_DESIRED_SNAPSHOT_BYTES {
                Ok(None)
            } else {
                Ok(Some(
                    decode_desired_snapshot(bytes)
                        .with_context(|| format!("decode delta {label} timeline blob"))?
                        .into_state(),
                ))
            }
        };
        return match (decode(from, "source")?, decode(to, "target")?) {
            (None, None) => Ok(StructuralDelta::default()),
            (None, Some(to)) => initial_state_delta(&to),
            (Some(from), None) => {
                let crate::DesiredState::TermModel(a) = from;
                Ok(structural_delta_of_terms(&a.facts().model, &empty_model()))
            }
            (Some(from), Some(to)) => state_delta(&from, &to),
        };
    }
    let from = decode_canonical_link_rows(from).context("decode delta source timeline blob")?;
    let to = decode_canonical_link_rows(to).context("decode delta target timeline blob")?;
    let mut d = StructuralDelta::default();
    for k in to.rows.keys() {
        if !from.rows.contains_key(k) {
            d.links_added.push(k.clone());
        }
    }
    for k in from.rows.keys() {
        if !to.rows.contains_key(k) {
            d.links_removed.push(k.clone());
        }
    }
    if from.kind == to.kind {
        for (key, attributes) in &to.rows {
            if from
                .rows
                .get(key)
                .is_some_and(|previous| previous != attributes)
            {
                d.links_changed.push(key.clone());
            }
        }
    }
    d.links_added.sort();
    d.links_removed.sort();
    d.links_changed.sort();
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_reconcile::{Evidence, ObservedLink};

    fn term_state(nodes: usize) -> crate::DesiredState {
        crate::term_model_tests::term("timeline_fixture", nodes)
    }

    fn observed(links: Vec<(&str, &str, &str, &str)>) -> ObservedTopology {
        let evidence = Evidence::import_now("test");
        ObservedTopology {
            name: "observed".into(),
            gathered_at: Utc::now(),
            devices: Vec::new(),
            links: links
                .into_iter()
                .map(
                    |(src_device, src_port, dst_device, dst_port)| ObservedLink {
                        src_device: src_device.into(),
                        src_port: src_port.into(),
                        dst_device: dst_device.into(),
                        dst_port: dst_port.into(),
                        cable_id: None,
                        connector_type: Some("LC".into()),
                        medium: None,
                        length_m: Some(1.0),
                        evidence: evidence.clone(),
                    },
                )
                .collect(),
        }
    }

    #[test]
    fn prepared_append_admits_proposed_payload_once_and_keeps_exact_blobs() {
        use super::super::canonical::{
            admission_observation, canonical_state_bytes, PreparedDesiredSnapshot,
        };
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let base = term_state(1);
        let state = term_state(2);
        let base_bytes = canonical_state_bytes(&base).unwrap();
        let expected = canonical_state_bytes(&state).unwrap();
        let count = admission_observation::count(&expected, || {
            let prepared = PreparedDesiredSnapshot::new(&state).unwrap();
            assert_eq!(prepared.bytes(), expected);
            let change =
                apply_prepared_state_change(&store, &base, &base_bytes, prepared, "genesis", None)
                    .unwrap();
            assert_eq!(store.get_blob(&change.result_state).unwrap(), expected);
            assert_eq!(store.get_blob(&change.base_state).unwrap(), base_bytes);
            assert_eq!(store.refs().unwrap().get("HEAD-desired"), Some(&change.id));
        });
        assert_eq!(count, 0, "proven term payload must not be re-decoded");
    }

    fn object_count(root: &std::path::Path) -> usize {
        std::fs::read_dir(root.join("timeline/objects/sha256"))
            .unwrap()
            .count()
    }

    #[test]
    fn change_rows_keep_link_lists_out_of_the_index() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let state = term_state(4);
        let change = apply_state_change(&store, &state, "genesis", None, None).unwrap();
        let lines = store.index_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].len() < 1024,
            "{} bytes: {}",
            lines[0].len(),
            lines[0]
        );
        assert!(lines[0].contains("\"kind\":\"change-v1\""), "{}", lines[0]);
        assert_eq!(
            load_expected_delta(&store, &change).unwrap(),
            initial_state_delta(&state).unwrap()
        );
    }

    #[test]
    fn index_row_kind_change_v1_is_read_and_any_other_kind_is_rejected() {
        let (base, result) = ("a".repeat(64), "b".repeat(64));
        for other in ["change", "change-v2", "racktwin.change-v1", ""] {
            let tmp = tempfile::tempdir().unwrap();
            let store = TimelineStore::open(tmp.path()).unwrap();
            store
                .append_index(&format!(
                    "{{\"kind\":\"{other}\",\"id\":\"old\",\"parent\":null,\"message\":\"m\",\
                     \"scope\":null,\"timestamp\":\"2026-01-01T00:00:00Z\",\"base_state\":\"{base}\",\
                     \"result_state\":\"{result}\",\"expected_delta\":{{\"links_added\":[],\
                     \"links_removed\":[],\"links_changed\":[]}}}}"
                ))
                .unwrap();
            store.set_ref("HEAD-desired", "old").unwrap();
            for error in [
                load_changes(&store).unwrap_err(),
                validate_desired_append(&store).unwrap_err(),
                resolve_ref(&store, "HEAD-desired").unwrap_err(),
            ] {
                assert_eq!(
                    format!("{error:#}"),
                    format!(
                        "timeline index line 1: unsupported timeline index row format: found \
                         {other}, accepted change-v1 or observed"
                    )
                );
            }
            let (index, refs, objects) = (
                store.index_lines().unwrap(),
                store.refs().unwrap(),
                object_count(tmp.path()),
            );
            let state = term_state(1);
            assert!(apply_state_change(&store, &state, "next", None, None).is_err());
            assert_eq!(store.index_lines().unwrap(), index);
            assert_eq!(store.refs().unwrap(), refs);
            assert_eq!(object_count(tmp.path()), objects);
        }
    }

    const PINNED_CHANGE_ROW: &str = concat!(
        r#"{"kind":"change-v1","id":"pinned-change","parent":null,"message":"pin","#,
        r#""scope":null,"timestamp":"2026-11-01T00:00:00Z","#,
        r#""base_state":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","#,
        r#""result_state":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","#,
        r#""expected_delta":{"blob":"dc8b3e51ebe9ea9524fa8e9dc52c42c33f87743ba2bc07571d81bd05e25d171d","#,
        r#""links_added":1,"links_removed":0,"links_changed":1}}"#
    );

    #[test]
    fn change_row_encoding_is_pinned() {
        let change = Change {
            kind: CHANGE_KIND.into(),
            id: "pinned-change".into(),
            parent: None,
            message: "pin".into(),
            scope: None,
            timestamp: "2026-11-01T00:00:00Z".parse().unwrap(),
            base_state: "a".repeat(64),
            result_state: "b".repeat(64),
            expected_delta: ExpectedDeltaRef {
                blob: "dc8b3e51ebe9ea9524fa8e9dc52c42c33f87743ba2bc07571d81bd05e25d171d".into(),
                links_added: 1,
                links_removed: 0,
                links_changed: 1,
            },
        };
        assert_eq!(serde_json::to_string(&change).unwrap(), PINNED_CHANGE_ROW);
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        store.append_index(PINNED_CHANGE_ROW).unwrap();
        assert_eq!(load_changes(&store).unwrap(), vec![change]);
    }

    #[test]
    fn expected_delta_reference_fails_closed() {
        use super::super::canonical::canonical_delta_bytes;
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let setup = || {
            let tmp = tempfile::tempdir().unwrap();
            let store = TimelineStore::open(tmp.path()).unwrap();
            let state = term_state(1);
            let change = apply_state_change(&store, &state, "genesis", None, None).unwrap();
            (tmp, store, change)
        };
        let blob_path = |tmp: &tempfile::TempDir, id: &str| {
            tmp.path()
                .join("timeline/objects/sha256")
                .join(format!("{id}.blob"))
        };
        // Same counts, different content: only the hash check can catch it.
        let (tmp, store, change) = setup();
        let other = StructuralDelta {
            links_added: vec![pair("a.p2", "b.p2")],
            ..StructuralDelta::default()
        };
        std::fs::write(
            blob_path(&tmp, &change.expected_delta.blob),
            canonical_delta_bytes(&other).unwrap(),
        )
        .unwrap();
        let error = format!("{:#}", load_expected_delta(&store, &change).unwrap_err());
        assert!(error.contains("timeline integrity failure"), "{error}");
        // A valid delta blob whose lengths differ from the row's counts.
        let (_tmp, store, mut change) = setup();
        let two = StructuralDelta {
            links_added: vec![pair("a.p1", "b.p1"), pair("a.p2", "b.p2")],
            ..StructuralDelta::default()
        };
        let bytes = canonical_delta_bytes(&two).unwrap();
        let id = super::super::canonical::state_bytes_id(&bytes);
        store.put_blob(&id, &bytes).unwrap();
        change.expected_delta.blob = id;
        let error = format!("{:#}", load_expected_delta(&store, &change).unwrap_err());
        assert!(error.contains("counts"), "{error}");
        // A state blob is not a delta.
        change.expected_delta.blob = change.base_state.clone();
        let error = format!("{:#}", load_expected_delta(&store, &change).unwrap_err());
        assert!(
            error.contains("unsupported structural delta format"),
            "{error}"
        );
        change.expected_delta.blob = change.result_state.clone();
        let error = format!("{:#}", load_expected_delta(&store, &change).unwrap_err());
        assert!(error.contains("not valid UTF-8"), "{error}");
        // A malformed reference is rejected when the index is parsed.
        let (tmp, store, change) = setup();
        let index = tmp.path().join("timeline/index.jsonl");
        let text = std::fs::read_to_string(&index).unwrap();
        std::fs::write(
            &index,
            text.replace(&change.expected_delta.blob, "not-a-hash"),
        )
        .unwrap();
        let error = format!("{:#}", load_changes(&store).unwrap_err());
        assert!(error.contains("content hash"), "{error}");
    }

    #[test]
    fn timeline_operations_admit_only_the_payloads_they_read() {
        use super::super::canonical::{admission_observation, canonical_state_bytes};
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let [s1, s2, s3, s4] = [1, 2, 3, 4].map(term_state);
        apply_state_change(&store, &s1, "c1", None, None).unwrap();
        let c2 = apply_state_change(&store, &s2, "c2", None, Some(&s1)).unwrap();
        apply_state_change(&store, &s3, "c3", None, Some(&s2)).unwrap();
        let scan = observed(vec![("leaf1", "p1", "server1", "nic1")]);
        capture_observed(&store, &scan, "scan").unwrap();
        // s1 is c1's result and c2's base: history no operation below reads.
        let s1_bytes = canonical_state_bytes(&s1).unwrap();
        let count = admission_observation::count(&s1_bytes, || {
            validate_desired_append(&store).unwrap();
            validate_observed_append(&store).unwrap();
            validate_desired_base(&store, Some(&s3)).unwrap();
            apply_state_change(&store, &s4, "c4", None, Some(&s3)).unwrap();
            capture_observed(&store, &scan, "scan").unwrap();
        });
        assert_eq!(count, 0, "appends must not re-decode unread history");
        // Revert restores c2's base, so it must decode exactly that payload.
        let count = admission_observation::count(&s1_bytes, || {
            revert_target_snapshot(&store, &c2.id).unwrap();
        });
        assert_eq!(count, 1, "revert decodes its target base once");
    }

    #[test]
    fn desired_append_rejects_a_corrupt_head_state_blob_before_mutation() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let [s1, s2, s3] = [1, 2, 3].map(term_state);
        apply_state_change(&store, &s1, "c1", None, None).unwrap();
        let c2 = apply_state_change(&store, &s2, "c2", None, Some(&s1)).unwrap();
        let blob = tmp
            .path()
            .join("timeline/objects/sha256")
            .join(format!("{}.blob", c2.result_state));
        std::fs::write(blob, b"desired-v1\nnot the model\n").unwrap();
        let (index, refs, objects) = (
            store.index_lines().unwrap(),
            store.refs().unwrap(),
            object_count(tmp.path()),
        );
        let error = apply_state_change(&store, &s3, "c3", None, Some(&s2)).unwrap_err();
        assert!(
            format!("{error:#}").contains("timeline integrity failure"),
            "{error:#}"
        );
        assert_eq!(store.index_lines().unwrap(), index);
        assert_eq!(store.refs().unwrap(), refs);
        assert_eq!(object_count(tmp.path()), objects);
    }

    #[test]
    fn timeline_index_rejects_malformed_rows_without_reading_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let c1 = apply_state_change(&store, &term_state(1), "genesis", None, None).unwrap();
        let scan = observed(vec![("leaf1", "p1", "server1", "nic1")]);
        let observed_commit = capture_observed(&store, &scan, "scan").unwrap();
        let index_path = tmp.path().join("timeline/index.jsonl");
        let clean = std::fs::read(&index_path).unwrap();
        let with_row = |change: &Change| {
            let mut bytes = clean.clone();
            bytes.extend(serde_json::to_string(change).unwrap().bytes());
            bytes.push(b'\n');
            std::fs::write(&index_path, bytes).unwrap();
        };
        let mut row = c1.clone();
        row.id = "fresh-id".into();
        row.parent = Some(c1.id.clone());

        // Case 1: a malformed blob id rejects without any blob read.
        row.base_state = "not-a-hash".into();
        with_row(&row);
        let (index, refs, objects) = (
            store.index_lines().unwrap(),
            store.refs().unwrap(),
            object_count(tmp.path()),
        );
        for error in [
            validate_desired_append(&store).unwrap_err(),
            capture_observed(&store, &scan, "scan").unwrap_err(),
        ] {
            assert!(format!("{error:#}").contains("content hash"), "{error:#}");
        }
        assert_eq!(store.index_lines().unwrap(), index);
        assert_eq!(store.refs().unwrap(), refs);
        assert_eq!(object_count(tmp.path()), objects);

        // Case 2: forward and cross-kind parents.
        row.base_state = c1.base_state.clone();
        for (parent, expected) in [
            ("later-id".to_string(), "forward parent"),
            (observed_commit.id.clone(), "cross-kind"),
        ] {
            row.parent = Some(parent);
            with_row(&row);
            let error = validate_desired_append(&store).unwrap_err();
            assert!(format!("{error:#}").contains(expected), "{error:#}");
        }
    }

    #[test]
    fn prepared_append_preserves_base_header_rejection() {
        use super::super::canonical::PreparedDesiredSnapshot;
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let base = term_state(1);
        let next = term_state(2);
        let prepared = PreparedDesiredSnapshot::new(&next).unwrap();
        let error = apply_prepared_state_change(&store, &base, b"broken\n", prepared, "bad", None)
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "unsupported timeline format: found broken, accepted desired-v1 or observed"
        );
        assert!(store.index_lines().unwrap().is_empty());
        assert!(store.refs().unwrap().is_empty());
        assert_eq!(
            std::fs::read_dir(tmp.path().join("timeline/objects/sha256"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn encoded_append_still_admits_bytes_even_after_a_separate_preflight() {
        use super::super::canonical::{admission_observation, canonical_state_bytes};
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let base = term_state(1);
        let state = term_state(2);
        let base_bytes = canonical_state_bytes(&base).unwrap();
        let bytes = canonical_state_bytes(&state).unwrap();
        let count = admission_observation::count(&bytes, || {
            decode_desired_snapshot(&bytes).unwrap();
            apply_encoded_state_change(&store, &base, &base_bytes, &state, &bytes, "public", None)
                .unwrap();
        });
        assert_eq!(
            count, 2,
            "an unrelated earlier admission cannot authorize public bytes"
        );
        let before = store.index_lines().unwrap();
        let mut tampered = bytes.clone();
        let last = tampered.len() - 2;
        tampered[last] ^= 1;
        let error =
            apply_encoded_state_change(&store, &base, &base_bytes, &state, &tampered, "bad", None)
                .unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<super::super::canonical::CanonicalLinkRowsError>(),
                Some(super::super::canonical::CanonicalLinkRowsError::Desired(
                    super::super::canonical::DesiredCodecError::CompleteSnapshot { .. }
                ))
            ),
            "tampered payload must fail admission, not the later parent check: {error:#}"
        );
        assert_eq!(store.index_lines().unwrap(), before);
    }

    #[test]
    fn prepared_append_checks_history_before_noop_and_preserves_rejection_writes() {
        use super::super::canonical::{canonical_state_bytes, PreparedDesiredSnapshot};
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let base = term_state(1);
        let state = term_state(2);
        apply_prepared_state_change(
            &store,
            &base,
            &canonical_state_bytes(&base).unwrap(),
            PreparedDesiredSnapshot::new(&state).unwrap(),
            "first",
            None,
        )
        .unwrap();
        let object_count = || {
            std::fs::read_dir(tmp.path().join("timeline/objects/sha256"))
                .unwrap()
                .count()
        };
        let objects = object_count();
        let refs = store.refs().unwrap();
        let index = store.index_lines().unwrap();
        let error = apply_prepared_state_change(
            &store,
            &state,
            &canonical_state_bytes(&state).unwrap(),
            PreparedDesiredSnapshot::new(&state).unwrap(),
            "same",
            None,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "no desired-state change: result is identical to base"
        );
        assert_eq!(store.index_lines().unwrap(), index);
        store.append_index("{broken prior history").unwrap();
        let broken_index = store.index_lines().unwrap();
        let error = apply_prepared_state_change(
            &store,
            &state,
            &canonical_state_bytes(&state).unwrap(),
            PreparedDesiredSnapshot::new(&state).unwrap(),
            "same",
            None,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("timeline index line"),
            "{error:#}"
        );
        assert_eq!(store.index_lines().unwrap(), broken_index);
        assert_eq!(store.refs().unwrap(), refs);
        assert_eq!(object_count(), objects);
    }

    #[test]
    fn apply_advances_head_and_rejects_noop() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let v2 = term_state(2);

        let c1 = apply_state_change(&store, &v1, "genesis", None, None).unwrap();
        assert_eq!(store.refs().unwrap().get("HEAD-desired").unwrap(), &c1.id);

        let c2 = apply_state_change(&store, &v2, "add node", None, Some(&v1)).unwrap();
        assert_eq!(c2.parent.as_deref(), Some(c1.id.as_str()));

        assert!(apply_state_change(&store, &v2, "again", None, Some(&v2)).is_err());
    }

    #[test]
    fn revert_is_involution_on_state_id() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let v2 = term_state(2);
        let c1 = apply_state_change(&store, &v1, "genesis", None, None).unwrap();
        let c2 = apply_state_change(&store, &v2, "add", None, Some(&v1)).unwrap();
        let rev = revert_change(&store, &c2.id).unwrap();
        assert_eq!(rev.result_state, c1.result_state);
        assert!(rev.message.starts_with("Revert"));
    }

    #[test]
    fn revert_of_genesis_succeeds_to_empty_state() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let genesis = apply_state_change(&store, &v1, "genesis", None, None).unwrap();
        let expected_delta = initial_state_delta(&v1).unwrap();
        assert_eq!(
            store.get_blob(&genesis.expected_delta.blob).unwrap(),
            super::super::canonical::canonical_delta_bytes(&expected_delta).unwrap(),
        );
        // reverting genesis must NOT error and must point result at the empty-state id
        let rev = revert_change(&store, &genesis.id).unwrap();
        assert!(rev.message.starts_with("Revert"));
        assert_eq!(rev.result_state, genesis.base_state);
        // base_state of genesis is now a real, readable blob (the canonical empty design)
        assert!(store.get_blob(&genesis.base_state).is_ok());
    }

    #[test]
    fn structural_from_canonical_same_kind_changed_and_cross_kind_rejected_for_terms() {
        use super::super::canonical::canonical_state_bytes;
        // same-kind observed vs observed: a length change => links_changed
        let o1 = b"observed\na.p1\tb.p1\tLC\t1.000\n".to_vec();
        let o2 = b"observed\na.p1\tb.p1\tLC\t2.500\n".to_vec();
        let sd = structural_from_canonical(&o1, &o2).unwrap();
        assert!(sd.links_added.is_empty() && sd.links_removed.is_empty());
        assert_eq!(
            sd.links_changed,
            vec![("a.p1".to_string(), "b.p1".to_string())]
        );

        // cross-kind term desired vs observed directs callers to `plan`
        let d1 = canonical_state_bytes(&term_state(1)).unwrap();
        let err = structural_from_canonical(&d1, &o1).unwrap_err().to_string();
        assert!(err.contains("plan"), "{err}");
    }

    #[test]
    fn resolve_ref_named_and_relative() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let v2 = term_state(2);
        let c1 = apply_state_change(&store, &v1, "genesis", None, None).unwrap();
        let _c2 = apply_state_change(&store, &v2, "add", None, Some(&v1)).unwrap();
        match resolve_ref(&store, "HEAD-desired~1").unwrap() {
            TimelineRef::Change(c) => assert_eq!(c.id, c1.id),
            _ => panic!("expected change"),
        }
    }

    #[test]
    fn timeline_index_and_ref_parsing_fail_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let first = apply_state_change(&store, &v1, "genesis", None, None).unwrap();

        let mut ambiguous = first.clone();
        ambiguous.id = "abcd-second-change".into();
        let mut first_with_prefix = first;
        first_with_prefix.id = "abcd-first-change".into();
        store
            .append_index(&serde_json::to_string(&first_with_prefix).unwrap())
            .unwrap();
        store
            .append_index(&serde_json::to_string(&ambiguous).unwrap())
            .unwrap();

        let error = resolve_ref(&store, "abcd").unwrap_err().to_string();
        assert!(error.contains("ambiguous"), "{error}");
        let error = revert_change(&store, "abcd").unwrap_err().to_string();
        assert!(error.contains("ambiguous"), "{error}");
        let error = resolve_ref(&store, "HEAD-desired~not-a-number")
            .unwrap_err()
            .to_string();
        assert!(error.contains("relative depth"), "{error}");

        store
            .append_index("{malformed timeline index json")
            .unwrap();
        let error = format!("{:#}", load_changes(&store).unwrap_err());
        assert!(error.contains("timeline index line"), "{error}");
    }

    #[test]
    fn timeline_index_rejects_unknown_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let change = apply_state_change(&store, &term_state(1), "genesis", None, None).unwrap();
        let mut value = serde_json::to_value(change).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("future_guess".into(), serde_json::json!(true));
        store.append_index(&value.to_string()).unwrap();

        let error = format!("{:#}", load_changes(&store).unwrap_err());
        assert!(error.contains("unknown field"), "{error}");
    }

    #[test]
    fn append_operations_reject_corrupt_index_before_mutating_timeline() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let v1 = term_state(1);
        let v2 = term_state(2);
        apply_state_change(&store, &v1, "genesis", None, None).unwrap();
        store.append_index("{malformed existing index").unwrap();

        let refs_before = store.refs().unwrap();
        let index_before = store.index_lines().unwrap();
        let desired_error = format!(
            "{:#}",
            apply_state_change(&store, &v2, "must fail", None, Some(&v1)).unwrap_err()
        );
        assert!(
            desired_error.contains("timeline index line"),
            "{desired_error}"
        );
        assert_eq!(store.refs().unwrap(), refs_before);
        assert_eq!(store.index_lines().unwrap(), index_before);

        let observed_error = format!(
            "{:#}",
            capture_observed(
                &store,
                &observed(vec![("leaf1", "p1", "server1", "nic1")]),
                "must fail",
            )
            .unwrap_err()
        );
        assert!(
            observed_error.contains("timeline index line"),
            "{observed_error}"
        );
        assert_eq!(store.refs().unwrap(), refs_before);
        assert_eq!(store.index_lines().unwrap(), index_before);
    }

    #[test]
    fn append_operations_reject_dangling_or_cross_kind_refs_before_mutation() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let desired = term_state(1);
        let change = apply_state_change(&store, &desired, "genesis", None, None).unwrap();
        let observed_commit = capture_observed(
            &store,
            &observed(vec![("leaf1", "p1", "server1", "nic1")]),
            "scan",
        )
        .unwrap();

        store.set_ref("HEAD-desired", &observed_commit.id).unwrap();
        let refs_before = store.refs().unwrap();
        let index_before = store.index_lines().unwrap();
        let error = apply_state_change(&store, &term_state(2), "cross-kind", None, Some(&desired))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("HEAD-desired") && error.contains("observed"),
            "{error}"
        );
        assert_eq!(store.refs().unwrap(), refs_before);
        assert_eq!(store.index_lines().unwrap(), index_before);

        store.set_ref("HEAD-desired", &change.id).unwrap();
        store
            .set_ref("HEAD-observed", "missing-observed-id")
            .unwrap();
        let refs_before = store.refs().unwrap();
        let index_before = store.index_lines().unwrap();
        let error = capture_observed(
            &store,
            &observed(vec![("leaf1", "p2", "server2", "nic1")]),
            "dangling",
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("HEAD-observed") && error.contains("unknown"),
            "{error}"
        );
        assert_eq!(store.refs().unwrap(), refs_before);
        assert_eq!(store.index_lines().unwrap(), index_before);
    }

    #[test]
    fn structural_diff_rejects_invalid_utf8_and_malformed_rows() {
        let error = format!(
            "{:#}",
            structural_from_canonical(b"desired-v1\n\xff\n", b"desired-v1\n").unwrap_err()
        );
        assert!(error.contains("UTF-8"), "{error}");

        let error = format!(
            "{:#}",
            structural_from_canonical(b"observed\na\tb\textra\n", b"observed\n").unwrap_err()
        );
        assert!(error.contains("columns"), "{error}");
    }

    #[test]
    fn resolve_ref_walks_observed_parent_chain() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let o1 = capture_observed(
            &store,
            &observed(vec![("leaf1", "p1", "server1", "nic1")]),
            "scan",
        )
        .unwrap();
        let o2 = capture_observed(
            &store,
            &observed(vec![("leaf1", "p1", "server1", "nic1")]),
            "scan",
        )
        .unwrap();
        let o3 = capture_observed(
            &store,
            &observed(vec![
                ("leaf1", "p1", "server1", "nic1"),
                ("leaf1", "p2", "server2", "nic1"),
            ]),
            "scan",
        )
        .unwrap();

        match resolve_ref(&store, "HEAD-observed~1").unwrap() {
            TimelineRef::Observed(o) => assert_eq!(o.id, o2.id),
            _ => panic!("expected observed commit"),
        }

        let short_o3 = &o3.id[..12];
        match resolve_ref(&store, &format!("{short_o3}~2")).unwrap() {
            TimelineRef::Observed(o) => assert_eq!(o.id, o1.id),
            _ => panic!("expected observed commit"),
        }

        assert!(resolve_ref(&store, "HEAD-observed~3")
            .unwrap_err()
            .to_string()
            .contains("walks past the root"));
    }

    #[test]
    fn expected_delta_ref_counts_term_runs_and_verifies_run_counts() {
        use super::super::canonical::canonical_delta_bytes;
        use fabric_reconcile::delta::LinkRun;

        let run = |row: &str, count: u64| LinkRun {
            term: "pod".into(),
            row: row.into(),
            context: Vec::new(),
            count,
        };
        let delta = StructuralDelta {
            runs_added: vec![run("c_add_a", 3), run("c_add_b", 2)],
            runs_removed: vec![run("c_rem", 4)],
            runs_changed: vec![run("c_chg", 5)],
            ..StructuralDelta::default()
        };
        let expected = ExpectedDeltaRef::new("0".repeat(64), &delta);
        assert_eq!(expected.links_added, 5);
        assert_eq!(expected.links_removed, 4);
        assert_eq!(expected.links_changed, 5);
        assert!(!expected.is_empty());

        let tmp = tempfile::tempdir().unwrap();
        let store = TimelineStore::open(tmp.path()).unwrap();
        let s1 = term_state(1);
        let s2 = term_state(2);
        let b1 = super::super::canonical::canonical_state_bytes(&s1).unwrap();
        let b2 = super::super::canonical::canonical_state_bytes(&s2).unwrap();
        let id1 = state_bytes_id(&b1);
        let id2 = state_bytes_id(&b2);
        store.put_blob(&id1, &b1).unwrap();
        store.put_blob(&id2, &b2).unwrap();
        let delta_bytes = canonical_delta_bytes(&delta).unwrap();
        let mut change = append_change(
            &store,
            None,
            "runs".into(),
            None,
            id1,
            id2,
            &delta_bytes,
            &delta,
        )
        .unwrap();
        assert_eq!(change.expected_delta.links_added, 5);
        assert_eq!(change.expected_delta.links_removed, 4);
        assert_eq!(change.expected_delta.links_changed, 5);
        assert_eq!(load_expected_delta(&store, &change).unwrap(), delta);

        change.expected_delta.links_changed = 0;
        let err = format!("{:#}", load_expected_delta(&store, &change).unwrap_err());
        assert!(err.contains("counts"), "{err}");
    }
}
