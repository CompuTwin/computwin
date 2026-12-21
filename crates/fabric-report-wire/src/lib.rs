//! Versioned, lossless wire contract for exact validation-report metadata
//! (`computwin.validation-report/v1`).
//!
//! This crate depends only on `serde`/`serde_json`, so the same strict codec is
//! linked by the native CLI (through `fabric-validate`) and by the
//! native viewer and validation services.
//!
//! The in-process `fabric_validate::ValidationReport` keeps every count, sequence, and group
//! identity as an exact `u64`. JavaScript consumers decode JSON numbers as
//! IEEE-754 doubles, which merge distinct values above
//! `Number.MAX_SAFE_INTEGER`. This contract therefore encodes every `u64` as a
//! canonical decimal string ([`WireU64`]) and carries no raw JSON numbers.
//!
//! The one accepted schema identity is [`VALIDATION_REPORT_WIRE_SCHEMA`]; any
//! other is rejected with the common unsupported-format message. The shared
//! JSON Schema and decoder corpus live in `contracts/validation-report/v1/`.
//! The TypeScript decoder in `packages/contracts/src/validation_report.ts`
//! implements the same strict checks, and both test suites run the same corpus
//! so the two decoders cannot drift silently.
//!
//! The contract covers the exact ledger metadata and the one
//! validation verdict (RT-ARCH-771): `passed` is the overall verdict, the
//! conjunction of `checks_passed` (no Error findings), the authority policy
//! and any warning denial, each carried with its detail; then duration,
//! summary, display filter, omitted count, categories, and groups. Visible
//! check rows keep their existing JSON representation and are not part of this
//! contract.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};

/// Report severity on the wire. `fabric_validate::CheckSeverity` converts
/// into this type one-to-one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSeverity {
    Error,
    Warning,
    Info,
}

/// Exact source ordinal domain named by under-subscription group evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchOrdinalSource {
    ExactSwitchOrdinal,
}

/// Group-level statement that variable parameters belong to each instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerInstanceParameters {
    ReconstructedPerInstance,
}

/// Exact source ordinal domain named by cable-length group evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CableLengthEvidenceSource {
    ExactConnectionOrdinal,
    ExactConnectorOrdinal,
}

/// Tagged shared evidence for one compact finding group.
///
/// Each kind is bound to exactly one check identity and severity
/// ([`FindingGroupEvidence::bound_check`]); the lossless wire decoder rejects
/// a group whose classification disagrees with its evidence kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FindingGroupEvidence {
    UnderSubscribed {
        source: SwitchOrdinalSource,
        parameters: PerInstanceParameters,
    },
    CableLengthExceeded {
        source: CableLengthEvidenceSource,
    },
}

/// Compact JSON, byte-identical to the former untyped `serde_json::Value`
/// rendering used by human CLI output.
impl std::fmt::Display for FindingGroupEvidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = serde_json::to_value(self).map_err(|_| std::fmt::Error)?;
        write!(f, "{value}")
    }
}

impl FindingGroupEvidence {
    /// The only check identity and severity this evidence kind may classify.
    pub const fn bound_check(self) -> (&'static str, WireSeverity) {
        match self {
            Self::UnderSubscribed { .. } => ("verify.OversubRatio", WireSeverity::Info),
            Self::CableLengthExceeded { .. } => {
                ("verify.CableLengthFeasibility", WireSeverity::Warning)
            }
        }
    }
}

/// Schema identity of the wire report.
pub const VALIDATION_REPORT_WIRE_SCHEMA: &str = "computwin.validation-report/v1";

/// Caller-selected authority policy of one validation run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireAuthorityPolicy {
    DiagnosticReview,
    RequireChecked,
}

/// Strongest evidence the validation run produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireEvidenceLevel {
    Checked,
    DiagnosticOnly,
    Unchecked,
    Unclassified,
}

impl WireAuthorityPolicy {
    /// The acceptance table: diagnostic review accepts any evidence;
    /// require-checked accepts only checked evidence.
    pub const fn accepts(self, evidence_level: WireEvidenceLevel) -> bool {
        match self {
            Self::DiagnosticReview => true,
            Self::RequireChecked => matches!(evidence_level, WireEvidenceLevel::Checked),
        }
    }
}

/// The authority half of the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityWire {
    pub policy: WireAuthorityPolicy,
    pub evidence_level: WireEvidenceLevel,
    pub policy_satisfied: bool,
}

/// One denied warning check that failed, with its exact finding count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeniedWarningWire {
    pub check_name: String,
    pub count: WireU64,
}

/// The warning-denial half of the verdict, present when the run denied
/// warnings (`--deny-warning`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarningDenialWire {
    /// Denied check names, unique, in the order given.
    pub denied_check_names: Vec<String>,
    /// Denied checks with failed warnings, in `denied_check_names` order.
    pub violations: Vec<DeniedWarningWire>,
    pub policy_satisfied: bool,
}

/// Longest canonical `u64` decimal (`18446744073709551615`).
const MAX_U64_DIGITS: usize = 20;

/// Exact `u64` encoded as a canonical base-10 string.
///
/// Decoding accepts only `0` or a nonzero digit followed by digits, at most
/// `u64::MAX`. Signs, fractions, exponents, whitespace, leading zeros, and JSON
/// numbers are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WireU64(pub u64);

/// Why a decimal string is not a canonical `u64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalU64Error {
    Empty,
    NonDigit,
    LeadingZero,
    Overflow,
}

impl fmt::Display for CanonicalU64Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Self::Empty => "empty",
            Self::NonDigit => "contains a non-digit",
            Self::LeadingZero => "has a leading zero",
            Self::Overflow => "exceeds u64::MAX",
        };
        write!(f, "invalid canonical u64: {reason}")
    }
}

/// Parse a canonical decimal `u64` without any lossy or lenient coercion.
pub fn parse_canonical_u64(text: &str) -> Result<u64, CanonicalU64Error> {
    if text.is_empty() {
        return Err(CanonicalU64Error::Empty);
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CanonicalU64Error::NonDigit);
    }
    if text.len() > 1 && text.starts_with('0') {
        return Err(CanonicalU64Error::LeadingZero);
    }
    if text.len() > MAX_U64_DIGITS {
        return Err(CanonicalU64Error::Overflow);
    }
    text.parse::<u64>().map_err(|_| CanonicalU64Error::Overflow)
}

impl Serialize for WireU64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WireU64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CanonicalVisitor;
        impl Visitor<'_> for CanonicalVisitor {
            type Value = WireU64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a canonical u64 decimal string")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<WireU64, E> {
                parse_canonical_u64(value).map(WireU64).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(CanonicalVisitor)
    }
}

/// Exact report summary on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSummaryWire {
    pub total: WireU64,
    pub passed: WireU64,
    pub failed_errors: WireU64,
    pub failed_warnings: WireU64,
    pub failed_informational: WireU64,
    pub grouped_findings: WireU64,
    pub owned_findings: WireU64,
}

/// Exact count for one check identity and severity on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingCategoryWire {
    pub check_name: String,
    pub severity: WireSeverity,
    pub count: WireU64,
    pub first_sequence: WireU64,
}

/// Exact repeated-finding group on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingGroupWire {
    pub group_id: WireU64,
    pub check_name: String,
    pub severity: WireSeverity,
    pub count: WireU64,
    pub first_sequence: WireU64,
    pub evidence: FindingGroupEvidence,
}

/// Lossless validation-report metadata (`computwin.validation-report/v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationReportWire {
    pub schema: String,
    /// The one verdict: `checks_passed`, the authority policy and any warning
    /// denial all hold.
    pub passed: bool,
    /// No Error findings.
    pub checks_passed: bool,
    pub authority: AuthorityWire,
    /// Present and `null` when no warning was denied.
    #[serde(deserialize_with = "required_nullable")]
    pub warning_denial: Option<WarningDenialWire>,
    pub duration_ms: WireU64,
    pub summary: ReportSummaryWire,
    /// Present and `null` when unfiltered. Using a custom deserializer keeps
    /// the field required, matching the shared JSON Schema.
    #[serde(deserialize_with = "required_nullable")]
    pub display_filter: Option<Vec<String>>,
    pub omitted_findings: WireU64,
    pub finding_categories: Vec<FindingCategoryWire>,
    pub finding_groups: Vec<FindingGroupWire>,
}

fn required_nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(deserializer)
}

/// Stable failure classes shared with the TypeScript decoder and the corpus in
/// `contracts/validation-report/v1/fixtures/cases.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportWireError {
    /// Malformed JSON, unknown/missing field, wrong type, or unknown tag.
    Structure(String),
    /// A `u64` field is not a canonical decimal string.
    U64(String),
    UnknownSchema(String),
    SummaryClassification,
    SummaryRepresentation,
    /// `passed` is not `checks_passed` and the authority and denial verdicts.
    Verdict,
    /// `checks_passed` is not "no failed Error findings".
    ChecksVerdict,
    /// `authority.policy_satisfied` disagrees with the acceptance table.
    Authority,
    /// The warning denial is inconsistent: no or duplicate names, a
    /// violation outside or out of order with the denied names, a zero count
    /// or one above the failed warnings, or `policy_satisfied` not equal to
    /// "no violations".
    WarningDenial,
    OmittedExceedsFailures,
    EmptyCategory {
        index: usize,
    },
    DuplicateCategory {
        index: usize,
    },
    CategorySequence {
        index: usize,
    },
    CategorySeverityTotal {
        severity: WireSeverity,
    },
    EmptyGroup {
        index: usize,
    },
    DuplicateGroup {
        index: usize,
    },
    GroupSequence {
        index: usize,
    },
    GroupTotal,
    EvidenceBinding {
        index: usize,
    },
    GroupCategory {
        index: usize,
    },
}

impl ReportWireError {
    /// Stable code compared against the shared decoder corpus.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Structure(_) => "structure",
            Self::U64(_) => "u64",
            Self::UnknownSchema(_) => "unknown_schema",
            Self::SummaryClassification => "summary_classification",
            Self::SummaryRepresentation => "summary_representation",
            Self::Verdict => "verdict",
            Self::ChecksVerdict => "checks_verdict",
            Self::Authority => "authority",
            Self::WarningDenial => "warning_denial",
            Self::OmittedExceedsFailures => "omitted",
            Self::EmptyCategory { .. } => "empty_category",
            Self::DuplicateCategory { .. } => "duplicate_category",
            Self::CategorySequence { .. } => "category_sequence",
            Self::CategorySeverityTotal { .. } => "category_severity_total",
            Self::EmptyGroup { .. } => "empty_group",
            Self::DuplicateGroup { .. } => "duplicate_group",
            Self::GroupSequence { .. } => "group_sequence",
            Self::GroupTotal => "group_total",
            Self::EvidenceBinding { .. } => "evidence_binding",
            Self::GroupCategory { .. } => "group_category",
        }
    }
}

impl fmt::Display for ReportWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Structure(message) | Self::U64(message) => {
                write!(f, "{}: {message}", self.code())
            }
            Self::UnknownSchema(schema) => f.write_str(&unsupported_schema(schema)),
            other => write!(f, "{}: {other:?}", other.code()),
        }
    }
}

impl std::error::Error for ReportWireError {}

/// Only the schema identity of a document, for naming another format.
#[derive(Deserialize)]
struct SchemaIdentity {
    schema: String,
}

/// The common rejection message for a schema other than
/// [`VALIDATION_REPORT_WIRE_SCHEMA`].
fn unsupported_schema(found: &str) -> String {
    format!(
        "unsupported validation report format: found {found}, accepted \
         {VALIDATION_REPORT_WIRE_SCHEMA}"
    )
}

fn decode_structure<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, ReportWireError> {
    serde_json::from_str(json).map_err(|error| {
        let message = error.to_string();
        if message.contains("canonical u64") {
            ReportWireError::U64(message)
        } else {
            ReportWireError::Structure(message)
        }
    })
}

impl ValidationReportWire {
    /// Strictly decode and semantically check one current wire report.
    ///
    /// A document with another schema identity fails with
    /// [`ReportWireError::UnknownSchema`] even when its fields differ from the
    /// current ones, so another format is named as such.
    pub fn decode_json(json: &str) -> Result<Self, ReportWireError> {
        let wire: Self = decode_structure(json).map_err(|error| {
            match serde_json::from_str::<SchemaIdentity>(json) {
                Ok(identity) if identity.schema != VALIDATION_REPORT_WIRE_SCHEMA => {
                    ReportWireError::UnknownSchema(identity.schema)
                }
                _ => error,
            }
        })?;
        wire.check()?;
        Ok(wire)
    }

    /// Serialize after the same semantic check the decoder applies.
    pub fn encode_json(&self) -> Result<String, ReportWireError> {
        self.check()?;
        serde_json::to_string(self).map_err(|error| ReportWireError::Structure(error.to_string()))
    }

    fn require_schema(&self, expected: &str) -> Result<(), ReportWireError> {
        if self.schema != expected {
            return Err(ReportWireError::UnknownSchema(self.schema.clone()));
        }
        Ok(())
    }

    /// Semantic invariants shared with the TypeScript decoder.
    ///
    /// The schema must be [`VALIDATION_REPORT_WIRE_SCHEMA`]; any other fails
    /// here with [`ReportWireError::UnknownSchema`].
    pub fn check(&self) -> Result<(), ReportWireError> {
        self.require_schema(VALIDATION_REPORT_WIRE_SCHEMA)?;
        self.check_semantics()
    }

    fn check_semantics(&self) -> Result<(), ReportWireError> {
        let s = &self.summary;
        if self.checks_passed != (s.failed_errors.0 == 0) {
            return Err(ReportWireError::ChecksVerdict);
        }
        let authority = &self.authority;
        if authority.policy_satisfied != authority.policy.accepts(authority.evidence_level) {
            return Err(ReportWireError::Authority);
        }
        if let Some(denial) = &self.warning_denial {
            check_warning_denial(denial, s.failed_warnings.0)?;
        }
        let denial_satisfied = self
            .warning_denial
            .as_ref()
            .is_none_or(|denial| denial.policy_satisfied);
        if self.passed != (self.checks_passed && authority.policy_satisfied && denial_satisfied) {
            return Err(ReportWireError::Verdict);
        }
        check_ledger(
            s,
            self.omitted_findings,
            &self.finding_categories,
            &self.finding_groups,
        )
    }
}

fn check_warning_denial(
    denial: &WarningDenialWire,
    failed_warnings: u64,
) -> Result<(), ReportWireError> {
    let mut names = BTreeSet::new();
    if denial.denied_check_names.is_empty()
        || !denial
            .denied_check_names
            .iter()
            .all(|name| names.insert(name.as_str()))
    {
        return Err(ReportWireError::WarningDenial);
    }
    let mut next = 0usize;
    for violation in &denial.violations {
        let Some(offset) = denial.denied_check_names[next..]
            .iter()
            .position(|name| *name == violation.check_name)
        else {
            return Err(ReportWireError::WarningDenial);
        };
        next += offset + 1;
        if violation.count.0 == 0 || violation.count.0 > failed_warnings {
            return Err(ReportWireError::WarningDenial);
        }
    }
    if denial.policy_satisfied != denial.violations.is_empty() {
        return Err(ReportWireError::WarningDenial);
    }
    Ok(())
}

/// Ledger invariants of a report.
fn check_ledger(
    s: &ReportSummaryWire,
    omitted_findings: WireU64,
    finding_categories: &[FindingCategoryWire],
    finding_groups: &[FindingGroupWire],
) -> Result<(), ReportWireError> {
    {
        let wide = |value: WireU64| u128::from(value.0);
        if wide(s.total)
            != wide(s.passed)
                + wide(s.failed_errors)
                + wide(s.failed_warnings)
                + wide(s.failed_informational)
        {
            return Err(ReportWireError::SummaryClassification);
        }
        if wide(s.total) != wide(s.grouped_findings) + wide(s.owned_findings) {
            return Err(ReportWireError::SummaryRepresentation);
        }
        let failures = s.total.0 - s.passed.0;
        if omitted_findings.0 > failures {
            return Err(ReportWireError::OmittedExceedsFailures);
        }

        let severity_limit = |severity: WireSeverity| match severity {
            WireSeverity::Error => s.failed_errors.0,
            WireSeverity::Warning => s.failed_warnings.0,
            WireSeverity::Info => s.failed_informational.0,
        };
        let mut category_keys = BTreeSet::new();
        let mut by_severity = [0u128; 3];
        for (index, category) in finding_categories.iter().enumerate() {
            if category.count.0 == 0 {
                return Err(ReportWireError::EmptyCategory { index });
            }
            if !category_keys.insert((
                category.check_name.as_str(),
                severity_rank(category.severity),
            )) {
                return Err(ReportWireError::DuplicateCategory { index });
            }
            if category.first_sequence.0 >= s.total.0 {
                return Err(ReportWireError::CategorySequence { index });
            }
            by_severity[severity_rank(category.severity)] += wide(category.count);
        }
        for severity in [
            WireSeverity::Error,
            WireSeverity::Warning,
            WireSeverity::Info,
        ] {
            if by_severity[severity_rank(severity)] > u128::from(severity_limit(severity)) {
                return Err(ReportWireError::CategorySeverityTotal { severity });
            }
        }

        let mut group_ids = BTreeSet::new();
        let mut grouped = 0u128;
        let mut grouped_by_category = std::collections::BTreeMap::<(&str, usize), u128>::new();
        for (index, group) in finding_groups.iter().enumerate() {
            if group.count.0 == 0 {
                return Err(ReportWireError::EmptyGroup { index });
            }
            if !group_ids.insert(group.group_id) {
                return Err(ReportWireError::DuplicateGroup { index });
            }
            if group.first_sequence.0 >= s.total.0 {
                return Err(ReportWireError::GroupSequence { index });
            }
            if group.evidence.bound_check() != (group.check_name.as_str(), group.severity) {
                return Err(ReportWireError::EvidenceBinding { index });
            }
            grouped += wide(group.count);
            let key = (group.check_name.as_str(), severity_rank(group.severity));
            let running = grouped_by_category.entry(key).or_default();
            *running += wide(group.count);
            let categorized = finding_categories
                .iter()
                .find(|category| {
                    category.check_name == group.check_name && category.severity == group.severity
                })
                .map_or(0, |category| wide(category.count));
            if *running > categorized {
                return Err(ReportWireError::GroupCategory { index });
            }
        }
        if grouped > wide(s.grouped_findings) {
            return Err(ReportWireError::GroupTotal);
        }
        Ok(())
    }
}

const fn severity_rank(severity: WireSeverity) -> usize {
    match severity {
        WireSeverity::Error => 0,
        WireSeverity::Warning => 1,
        WireSeverity::Info => 2,
    }
}
