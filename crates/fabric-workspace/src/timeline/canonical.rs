//! Deterministic canonical byte form + content hash for timeline states.

use std::collections::BTreeMap;
use std::str::Utf8Error;

use fabric_reconcile::{delta::normalize_endpoint, ObservedTopology};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Header line of a desired-state timeline blob.
pub const DESIRED_HEADER: &str = "desired-v1";
/// The timeline base when no desired model exists yet.
pub const EMPTY_DESIRED_SNAPSHOT_BYTES: &[u8] = b"desired-v1\n{\"kind\":\"empty\"}\n";
/// Header line of an observed-state timeline blob.
const OBSERVED_HEADER: &str = "observed";

/// Typed desired-state payload decoded by the workspace timeline owner.
#[derive(Debug, Clone)]
pub struct DesiredSnapshot {
    state: crate::DesiredState,
}

/// An operation-scoped preflight bound to the exact bytes encoded from `state`.
/// Fields stay private: callers cannot replace the payload, admitted snapshot,
/// or original state independently. Consumed by prepared timeline append.
///
/// The borrowed original cannot be changed while its preparation is in use:
/// ```compile_fail
/// use fabric_workspace::{DesiredState, timeline::canonical::PreparedDesiredSnapshot};
/// fn check(mut state: DesiredState, other: DesiredState) {
///     let prepared = PreparedDesiredSnapshot::new(&state).unwrap();
///     state = other;
///     println!("{}", prepared.bytes().len());
/// }
/// ```
/// The encoded payload also cannot be replaced after admission:
/// ```compile_fail
/// use fabric_workspace::{DesiredState, timeline::canonical::PreparedDesiredSnapshot};
/// fn check(state: DesiredState) {
///     let mut prepared = PreparedDesiredSnapshot::new(&state).unwrap();
///     prepared.bytes.clear();
/// }
/// ```
pub struct PreparedDesiredSnapshot<'a> {
    original: &'a crate::DesiredState,
    bytes: Vec<u8>,
    /// Where the sealed model document sits in `bytes`.
    document: std::ops::Range<usize>,
    /// The decoded payload, present when the bytes had to be decoded here. `None` when the state
    /// came from a decode whose validated document has this very SHA-256: those bytes are proven.
    snapshot: Option<DesiredSnapshot>,
}

impl<'a> PreparedDesiredSnapshot<'a> {
    /// Encode once and admit before the caller creates any workspace files. The bytes are decoded
    /// only when `state` does not carry the proof that a decode already validated them (a state
    /// built from sources, or one whose canonical encoding differs from what it was decoded from).
    /// Link-row validation remains the append operation's responsibility.
    pub fn new(state: &'a crate::DesiredState) -> anyhow::Result<Self> {
        let encoded = state.encode_after(format!("{DESIRED_HEADER}\n").as_bytes())?;
        let snapshot = if encoded.proven {
            None
        } else {
            Some(decode_desired_snapshot(&encoded.bytes)?)
        };
        Ok(Self {
            original: state,
            bytes: encoded.bytes,
            document: encoded.document,
            snapshot,
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The state these bytes were encoded from.
    pub fn state(&self) -> &'a crate::DesiredState {
        self.original
    }

    /// The sealed model document, a slice of [`Self::bytes`], validated by a decode in this
    /// process.
    pub fn document(&self) -> &[u8] {
        &self.bytes[self.document.clone()]
    }

    /// The integrity companion of [`Self::document`].
    pub fn seal(&self) -> anyhow::Result<Vec<u8>> {
        let crate::DesiredState::TermModel(model) = self.original;
        Ok(model.seal_bytes().to_vec())
    }

    /// The exact comparison rows of the prepared state.
    pub fn link_rows(&self) -> Result<CanonicalLinkRows, CanonicalLinkRowsError> {
        let state = self
            .snapshot
            .as_ref()
            .map_or(self.original, DesiredSnapshot::state);
        state_link_rows(state)
    }

    /// Whether the bytes were admitted without a decode here (the proof held).
    pub fn is_proven(&self) -> bool {
        self.snapshot.is_none()
    }
}

impl DesiredSnapshot {
    /// Borrow the recorded state.
    pub fn state(&self) -> &crate::DesiredState {
        &self.state
    }
    /// The complete desired model the snapshot records.
    pub fn into_state(self) -> crate::DesiredState {
        self.state
    }
}

/// Canonical history stores complete facts and producer metadata.
pub fn canonical_state_bytes(state: &crate::DesiredState) -> anyhow::Result<Vec<u8>> {
    Ok(state
        .encode_after(format!("{DESIRED_HEADER}\n").as_bytes())?
        .bytes)
}
/// Content identity of a complete snapshot, including producer metadata.
pub fn state_id(state: &crate::DesiredState) -> anyhow::Result<String> {
    Ok(state_bytes_id(&canonical_state_bytes(state)?))
}
/// `state_id` of bytes already produced by `canonical_state_bytes`, without
/// encoding the state again.
pub fn state_bytes_id(bytes: &[u8]) -> String {
    hash_hex(bytes)
}

/// Strict desired-state decode failures. Timeline data is physical truth, so
/// malformed or unknown fields must never be defaulted or skipped.
#[derive(Debug, Error)]
pub enum DesiredCodecError {
    #[error("invalid complete desired snapshot: {reason}")]
    CompleteSnapshot { reason: String },
    #[error("desired timeline blob is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] Utf8Error),

    #[error("unsupported desired timeline format: found {header}, accepted {DESIRED_HEADER}")]
    UnknownHeader { header: String },
}

/// Decode a canonical desired-state blob: the exact `desired-v1` header and the
/// complete model.
pub fn decode_desired_snapshot(bytes: &[u8]) -> Result<DesiredSnapshot, DesiredCodecError> {
    let header = blob_header(bytes)?;
    if header != DESIRED_HEADER {
        return Err(DesiredCodecError::UnknownHeader {
            header: header.to_string(),
        });
    }
    let body = bytes.get(DESIRED_HEADER.len() + 1..).unwrap_or_default();
    // A term model state carries the raw bytes of its file after its envelope line.
    if !crate::desired::is_term_body(body) {
        std::str::from_utf8(bytes)?;
    }
    #[cfg(test)]
    admission_observation::record(bytes);
    let state =
        crate::DesiredState::decode(body).map_err(|error| DesiredCodecError::CompleteSnapshot {
            reason: format!("{error:#}"),
        })?;
    Ok(DesiredSnapshot { state })
}

/// The header line of a timeline blob: its bytes up to the first newline, which must be UTF-8.
fn blob_header(bytes: &[u8]) -> Result<&str, Utf8Error> {
    let end = bytes
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end])
}

#[cfg(test)]
pub(super) mod admission_observation {
    use std::cell::RefCell;

    thread_local! {
        static WATCH: RefCell<Option<(Vec<u8>, usize)>> = const { RefCell::new(None) };
    }

    pub(super) fn record(bytes: &[u8]) {
        WATCH.with_borrow_mut(|watch| {
            if let Some((expected, count)) = watch {
                if expected == bytes {
                    *count += 1;
                }
            }
        });
    }

    pub(crate) fn count(bytes: &[u8], run: impl FnOnce()) -> usize {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                WATCH.with_borrow_mut(|watch| *watch = None);
            }
        }
        WATCH.with_borrow_mut(|watch| {
            assert!(watch.is_none(), "nested admission observation");
            *watch = Some((bytes.to_vec(), 0));
        });
        let _reset = Reset;
        run();
        WATCH.with_borrow(|watch| watch.as_ref().unwrap().1)
    }
}

/// Which kind of state a blob holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonKind {
    Desired,
    Observed,
}

/// Strict, normalized link rows used by structural timeline comparison.
#[derive(Debug, Clone)]
pub struct CanonicalLinkRows {
    pub kind: CanonKind,
    pub rows: BTreeMap<(String, String), String>,
}

/// Fail-closed decoder errors for desired/observed comparison blobs.
#[derive(Debug, Error)]
pub enum CanonicalLinkRowsError {
    #[error(transparent)]
    Desired(#[from] DesiredCodecError),
    #[error("timeline blob is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] Utf8Error),
    #[error(
        "unsupported timeline format: found {header}, accepted {DESIRED_HEADER} or {OBSERVED_HEADER}"
    )]
    UnknownHeader { header: String },
    #[error("observed timeline row {row}: expected 4 tab-separated columns, found {actual}")]
    ObservedColumnCount { row: usize, actual: usize },
    #[error("observed timeline row {row}: `{field}` must not be empty")]
    ObservedEmptyField { row: usize, field: &'static str },
    #[error("observed timeline row {row}: invalid `length_m` value `{value}`: {reason}")]
    ObservedLength {
        row: usize,
        value: String,
        reason: String,
    },
    #[error("timeline row {row} duplicates normalized link `{left}` <-> `{right}`")]
    DuplicateLink {
        row: usize,
        left: String,
        right: String,
    },
}

fn norm_pair(s: &str, d: &str) -> (String, String) {
    if s <= d {
        (s.to_string(), d.to_string())
    } else {
        (d.to_string(), s.to_string())
    }
}

/// Build the exact comparison key for one opaque port identity.
pub fn canonical_link_key(port_identity: &str) -> String {
    normalize_endpoint(port_identity)
}

fn insert_comparison_row(
    rows: &mut BTreeMap<(String, String), String>,
    row: usize,
    left: &str,
    right: &str,
    attributes: String,
) -> Result<(), CanonicalLinkRowsError> {
    let left = canonical_link_key(left);
    let right = canonical_link_key(right);
    let key = if left <= right {
        (left, right)
    } else {
        (right, left)
    };
    if rows.insert(key.clone(), attributes).is_some() {
        return Err(CanonicalLinkRowsError::DuplicateLink {
            row,
            left: key.0,
            right: key.1,
        });
    }
    Ok(())
}

/// Project only an already admitted snapshot; keep normalization and duplicate
/// checks identical to the public byte-taking path. Consumes the decoded model.
pub(super) fn desired_snapshot_link_rows(
    snapshot: DesiredSnapshot,
) -> Result<CanonicalLinkRows, CanonicalLinkRowsError> {
    state_link_rows(&snapshot.state)
}

/// A term model has no per-link rows: its comparison is by terms (`change::state_delta`), and
/// the file it holds was verified against its seal when it was read, so there is nothing to admit
/// row by row.
fn state_link_rows(
    _state: &crate::DesiredState,
) -> Result<CanonicalLinkRows, CanonicalLinkRowsError> {
    Ok(CanonicalLinkRows {
        kind: CanonKind::Desired,
        rows: BTreeMap::new(),
    })
}

/// Decode either canonical timeline kind into exact normalized link rows.
///
/// This is the only byte-to-structure path used by structural timeline diff.
/// Invalid UTF-8, headers, columns, numbers, and duplicate link identities are
/// errors rather than skipped/defaulted observations.
pub fn decode_canonical_link_rows(
    bytes: &[u8],
) -> Result<CanonicalLinkRows, CanonicalLinkRowsError> {
    let header = blob_header(bytes)?;
    match header {
        DESIRED_HEADER => {
            if !crate::desired::is_term_body(
                bytes.get(DESIRED_HEADER.len() + 1..).unwrap_or_default(),
            ) {
                std::str::from_utf8(bytes)?;
            }
            let snapshot = decode_desired_snapshot(bytes)?;
            desired_snapshot_link_rows(snapshot)
        }
        OBSERVED_HEADER => {
            let text = std::str::from_utf8(bytes)?;
            let mut rows = BTreeMap::new();
            for (index, line) in text.split_terminator('\n').skip(1).enumerate() {
                let row = index + 2;
                let columns = line.split('\t').collect::<Vec<_>>();
                if columns.len() != 4 {
                    return Err(CanonicalLinkRowsError::ObservedColumnCount {
                        row,
                        actual: columns.len(),
                    });
                }
                for (field, value) in [("src_endpoint", columns[0]), ("dst_endpoint", columns[1])] {
                    if value.is_empty() {
                        return Err(CanonicalLinkRowsError::ObservedEmptyField { row, field });
                    }
                }
                let length = if columns[3].is_empty() {
                    String::new()
                } else {
                    let parsed = columns[3].parse::<f64>().map_err(|error| {
                        CanonicalLinkRowsError::ObservedLength {
                            row,
                            value: columns[3].to_string(),
                            reason: error.to_string(),
                        }
                    })?;
                    if !parsed.is_finite() || parsed < 0.0 {
                        return Err(CanonicalLinkRowsError::ObservedLength {
                            row,
                            value: columns[3].to_string(),
                            reason: "must be finite and non-negative".into(),
                        });
                    }
                    format!("{parsed:.3}")
                };
                insert_comparison_row(
                    &mut rows,
                    row,
                    columns[0],
                    columns[1],
                    format!("{}\t{length}", columns[2]),
                )?;
            }
            Ok(CanonicalLinkRows {
                kind: CanonKind::Observed,
                rows,
            })
        }
        _ => Err(CanonicalLinkRowsError::UnknownHeader {
            header: header.to_string(),
        }),
    }
}

/// Header of a timeline blob holding one change's expected structural delta.
pub const STRUCTURAL_DELTA_V1_HEADER: &str = "structural-delta-v1";

/// Fail-closed codec errors for structural delta blobs.
#[derive(Debug, Error)]
pub enum DeltaCodecError {
    #[error("structural delta blob is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] Utf8Error),
    #[error(
        "unsupported structural delta format: found {header}, accepted {STRUCTURAL_DELTA_V1_HEADER}"
    )]
    UnknownHeader { header: String },
    #[error("structural delta blob body is invalid: {reason}")]
    Body { reason: String },
    #[error("structural delta `{list}` entry {index} has endpoints that are not ordered a <= b")]
    UnorderedPair { list: &'static str, index: usize },
    #[error("structural delta `{list}` is not strictly ascending at entry {index}")]
    NotAscending { list: &'static str, index: usize },
    #[error("structural delta blob is not in canonical form")]
    NotCanonical,
}

/// Mirror of `StructuralDelta` that rejects unknown fields.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeltaBody {
    links_added: Vec<(String, String)>,
    links_removed: Vec<(String, String)>,
    links_changed: Vec<(String, String)>,
    /// Runs of a term model's delta (RT-ARCH-1036); absent for a flat delta, so its bytes stay.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runs_added: Vec<fabric_reconcile::delta::LinkRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runs_removed: Vec<fabric_reconcile::delta::LinkRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    runs_changed: Vec<fabric_reconcile::delta::LinkRun>,
}

fn check_delta_lists(
    delta: &fabric_reconcile::delta::StructuralDelta,
) -> Result<(), DeltaCodecError> {
    for (list, keys) in [
        ("links_added", &delta.links_added),
        ("links_removed", &delta.links_removed),
        ("links_changed", &delta.links_changed),
    ] {
        for (index, key) in keys.iter().enumerate() {
            if key.0 > key.1 {
                return Err(DeltaCodecError::UnorderedPair { list, index });
            }
            if index > 0 && keys[index - 1] >= *key {
                return Err(DeltaCodecError::NotAscending { list, index });
            }
        }
    }
    for (list, runs) in [
        ("runs_added", &delta.runs_added),
        ("runs_removed", &delta.runs_removed),
        ("runs_changed", &delta.runs_changed),
    ] {
        for (index, run) in runs.iter().enumerate() {
            if run.count == 0 || (index > 0 && runs[index - 1] >= *run) {
                return Err(DeltaCodecError::NotAscending { list, index });
            }
        }
    }
    Ok(())
}

/// Canonical structural delta bytes: the header line, the compact JSON
/// object `{links_added, links_removed, links_changed}` and a final newline.
/// Each list must be strictly ascending with every pair ordered a <= b.
pub fn canonical_delta_bytes(
    delta: &fabric_reconcile::delta::StructuralDelta,
) -> Result<Vec<u8>, DeltaCodecError> {
    check_delta_lists(delta)?;
    let body = serde_json::to_vec(&DeltaBody {
        links_added: delta.links_added.clone(),
        links_removed: delta.links_removed.clone(),
        links_changed: delta.links_changed.clone(),
        runs_added: delta.runs_added.clone(),
        runs_removed: delta.runs_removed.clone(),
        runs_changed: delta.runs_changed.clone(),
    })
    .map_err(|error| DeltaCodecError::Body {
        reason: error.to_string(),
    })?;
    let mut bytes = Vec::with_capacity(STRUCTURAL_DELTA_V1_HEADER.len() + body.len() + 2);
    bytes.extend_from_slice(STRUCTURAL_DELTA_V1_HEADER.as_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(&body);
    bytes.push(b'\n');
    Ok(bytes)
}

/// Strictly decode a structural delta blob: exact header, no unknown
/// fields, the ordering rules of [`canonical_delta_bytes`], and bytes equal
/// to the canonical re-encoding.
pub fn decode_delta_blob(
    bytes: &[u8],
) -> Result<fabric_reconcile::delta::StructuralDelta, DeltaCodecError> {
    let text = std::str::from_utf8(bytes)?;
    let (header, body) = text.split_once('\n').unwrap_or((text, ""));
    if header != STRUCTURAL_DELTA_V1_HEADER {
        return Err(DeltaCodecError::UnknownHeader {
            header: header.to_string(),
        });
    }
    let body: DeltaBody = serde_json::from_str(body).map_err(|error| DeltaCodecError::Body {
        reason: error.to_string(),
    })?;
    let delta = fabric_reconcile::delta::StructuralDelta {
        links_added: body.links_added,
        links_removed: body.links_removed,
        links_changed: body.links_changed,
        runs_added: body.runs_added,
        runs_removed: body.runs_removed,
        runs_changed: body.runs_changed,
    };
    if canonical_delta_bytes(&delta)? != bytes {
        return Err(DeltaCodecError::NotCanonical);
    }
    Ok(delta)
}

/// Canonical bytes for an `ObservedTopology`: sorted, normalized link tuples.
/// `gathered_at`, evidence, and name are excluded (non-semantic).
pub fn canonical_observed_bytes(o: &ObservedTopology) -> Vec<u8> {
    let mut rows: Vec<(String, String, String, String)> = o
        .links
        .iter()
        .map(|l| {
            let src = l.src_port.clone();
            let dst = l.dst_port.clone();
            let (a, b) = norm_pair(&src, &dst);
            let conn = l.connector_type.clone().unwrap_or_default();
            let len = l.length_m.map(|m| format!("{:.3}", m)).unwrap_or_default();
            (a, b, conn, len)
        })
        .collect();
    rows.sort();
    let mut s = format!("{OBSERVED_HEADER}\n");
    for (a, b, c, len) in rows {
        s.push_str(&format!("{a}\t{b}\t{c}\t{len}\n"));
    }
    s.into_bytes()
}

fn hash_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let out = h.finalize();
    out.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Content id of an observed state.
pub fn observed_id(o: &ObservedTopology) -> String {
    hash_hex(&canonical_observed_bytes(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_reconcile::{Evidence, ObservedLink};

    fn observed_fab(links: Vec<(&str, &str)>) -> ObservedTopology {
        let evidence = Evidence::import_now("test");
        ObservedTopology {
            name: "observed".into(),
            gathered_at: chrono::Utc::now(),
            devices: Vec::new(),
            links: links
                .into_iter()
                .map(|(src, dst)| ObservedLink {
                    src_device: "dev".into(),
                    src_port: src.into(),
                    dst_device: "dev".into(),
                    dst_port: dst.into(),
                    cable_id: None,
                    connector_type: Some("LC".into()),
                    medium: None,
                    length_m: Some(1.0),
                    evidence: evidence.clone(),
                })
                .collect(),
        }
    }

    #[test]
    fn shuffled_identical_observed_topology_hashes_equal() {
        let a = observed_fab(vec![("a.p1", "b.p1"), ("c.p1", "d.p1")]);
        let b = observed_fab(vec![("d.p1", "c.p1"), ("b.p1", "a.p1")]);
        assert_eq!(observed_id(&a), observed_id(&b));
    }

    #[test]
    fn semantic_change_changes_the_observed_hash() {
        let a = observed_fab(vec![("a.p1", "b.p1")]);
        let b = observed_fab(vec![("a.p1", "b.p2")]);
        assert_ne!(observed_id(&a), observed_id(&b));
    }

    #[test]
    fn structural_delta_blob_is_canonical_and_strict() {
        use fabric_reconcile::delta::StructuralDelta;
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let delta = StructuralDelta {
            links_added: vec![pair("a.p1", "b.p1")],
            links_removed: vec![],
            links_changed: vec![pair("a.p2", "b.p2")],
            ..Default::default()
        };
        let sha = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let bytes = canonical_delta_bytes(&delta).unwrap();
        assert_eq!(
            bytes,
            b"structural-delta-v1\n{\"links_added\":[[\"a.p1\",\"b.p1\"]],\"links_removed\":[],\"links_changed\":[[\"a.p2\",\"b.p2\"]]}\n"
        );
        assert_eq!(bytes.len(), 107);
        assert_eq!(
            sha(&bytes),
            "dc8b3e51ebe9ea9524fa8e9dc52c42c33f87743ba2bc07571d81bd05e25d171d"
        );
        assert_eq!(decode_delta_blob(&bytes).unwrap(), delta);
        let empty = canonical_delta_bytes(&StructuralDelta::default()).unwrap();
        assert_eq!(empty.len(), 77);
        assert_eq!(
            sha(&empty),
            "43631da684cdb0330c01c569e20c46a61c452262975093b5a3e60a23abcd9142"
        );
        assert_eq!(
            decode_delta_blob(&empty).unwrap(),
            StructuralDelta::default()
        );

        let text = String::from_utf8(bytes.clone()).unwrap();
        let body = |json: &str| format!("structural-delta-v1\n{json}\n").into_bytes();
        let rejected: [(&str, Vec<u8>, &str); 7] = [
            (
                "desired-v1 header",
                text.replacen("structural-delta-v1", "desired-v1", 1)
                    .into_bytes(),
                "unsupported structural delta format",
            ),
            (
                "unknown field",
                body(r#"{"links_added":[],"links_removed":[],"links_changed":[],"extra":[]}"#),
                "unknown field",
            ),
            (
                "unsorted",
                body(
                    r#"{"links_added":[["b.p1","c.p1"],["a.p1","b.p1"]],"links_removed":[],"links_changed":[]}"#,
                ),
                "ascending",
            ),
            (
                "duplicate",
                body(
                    r#"{"links_added":[["a.p1","b.p1"],["a.p1","b.p1"]],"links_removed":[],"links_changed":[]}"#,
                ),
                "ascending",
            ),
            (
                "reversed pair",
                body(r#"{"links_added":[["b.p1","a.p1"]],"links_removed":[],"links_changed":[]}"#),
                "ordered",
            ),
            (
                "pretty-printed",
                format!(
                    "structural-delta-v1\n{}\n",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "links_added": [["a.p1", "b.p1"]],
                        "links_removed": [],
                        "links_changed": [["a.p2", "b.p2"]],
                    }))
                    .unwrap()
                )
                .into_bytes(),
                "canonical",
            ),
            (
                "missing final newline",
                bytes[..bytes.len() - 1].to_vec(),
                "canonical",
            ),
        ];
        for (name, bytes, needle) in rejected {
            let error = decode_delta_blob(&bytes).unwrap_err().to_string();
            assert!(error.contains(needle), "{name}: {error}");
        }
        let unsorted = StructuralDelta {
            links_added: vec![pair("b.p1", "c.p1"), pair("a.p1", "b.p1")],
            ..StructuralDelta::default()
        };
        assert!(canonical_delta_bytes(&unsorted)
            .unwrap_err()
            .to_string()
            .contains("ascending"));
        assert!(matches!(
            decode_canonical_link_rows(&bytes),
            Err(CanonicalLinkRowsError::UnknownHeader { ref header })
                if header == STRUCTURAL_DELTA_V1_HEADER
        ));
    }

    #[test]
    fn desired_snapshot_header_v1_is_read_and_any_other_is_rejected() {
        let state = crate::term_model_tests::term("hdr", 1);
        let bytes = canonical_state_bytes(&state).unwrap();
        assert!(bytes.starts_with(b"desired-v1\n"));
        decode_desired_snapshot(&bytes).unwrap().into_state();
        for other in [
            "desired-v2",
            "desired",
            "desired-v0",
            "racktwin.desired",
            "",
        ] {
            let mut tampered = format!("{other}\n").into_bytes();
            tampered.extend_from_slice(&bytes[DESIRED_HEADER.len() + 1..]);
            let error = decode_desired_snapshot(&tampered).unwrap_err();
            assert!(
                matches!(
                    error,
                    DesiredCodecError::UnknownHeader { ref header } if header == other
                ),
                "{other}: {error}"
            );
            assert_eq!(
                error.to_string(),
                format!("unsupported desired timeline format: found {other}, accepted desired-v1")
            );
        }
    }

    #[test]
    fn desired_snapshot_decoder_rejects_invalid_utf8() {
        let invalid_utf8 = decode_desired_snapshot(b"desired-v1\nFib\xffer\n").unwrap_err();
        assert!(matches!(invalid_utf8, DesiredCodecError::InvalidUtf8(_)));
    }
}
