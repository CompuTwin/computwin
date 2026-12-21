//! # fabric-validate
//!
//! Multi-stage validation for datacenter fabric topologies.
//!
//! Verifies that constructed networks satisfy design intent:
//! reachability, bandwidth (lane-based), connectivity, symmetry, and resilience.

pub mod conductor_checks;
pub mod domains;
pub mod invariant_descriptors;
mod location;
pub mod producer_checks;
pub mod report_wire;
pub use location::TopologyLocation;
#[cfg(feature = "graph")]
pub mod composed_report;
#[cfg(feature = "graph")]
pub mod graph;
#[cfg(feature = "graph")]
pub mod placement_diagnostics;
#[cfg(feature = "graph")]
pub mod structure_cable_diagnostics;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Instant;

/// Severity of a check result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckSeverity {
    Error,
    Warning,
    Info,
}

/// Pipeline stage where a check runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineStage {
    Intent,
    Structure,
    Graph,
}

/// Canonical identity and pipeline ownership of one production check.
///
/// Check implementations use the descriptor to create their results, and
/// callers enumerate the same descriptors when validating filter/policy
/// names. A check name therefore has one owning definition rather than a
/// second CLI-maintained string registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CheckDescriptor {
    name: &'static str,
    stage: PipelineStage,
}

impl CheckDescriptor {
    pub const fn new(name: &'static str, stage: PipelineStage) -> Self {
        Self { name, stage }
    }

    pub const fn name(self) -> &'static str {
        self.name
    }

    pub const fn stage(self) -> PipelineStage {
        self.stage
    }

    pub fn pass(self, message: impl Into<String>) -> CheckResult {
        CheckResult::pass(self.name, self.stage, message)
    }

    pub fn fail(self, severity: CheckSeverity, message: impl Into<String>) -> CheckResult {
        CheckResult::fail(self.name, severity, self.stage, message)
    }
}

/// Framework-owned failure emitted when exact GraphIR tier facts cannot be
/// prepared or become detached from the graph being checked.
pub const PREPARED_TIER_FACTS_CHECK: CheckDescriptor =
    CheckDescriptor::new("graph.prepared_tier_facts", PipelineStage::Graph);

/// Enumerate every check reachable from the production validation suites.
///
/// Module-level registries are composed here without copying their names.
/// `fabric-verify` and the CLI retain ownership of their own check families.
pub fn production_check_descriptors() -> impl Iterator<Item = CheckDescriptor> {
    #[cfg(feature = "graph")]
    let graph_descriptors = graph::production_graph_checks()
        .iter()
        .map(|check| check.descriptor())
        .collect::<Vec<_>>();
    #[cfg(not(feature = "graph"))]
    let graph_descriptors: Vec<CheckDescriptor> = Vec::new();

    graph_descriptors
        .into_iter()
        .chain(std::iter::once(PREPARED_TIER_FACTS_CHECK))
}

/// A recommendation for how to fix a failed check: a plain explanation.
/// Native designs are edited in Verilog, so there is no document section or
/// before/after snippet to carry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub explanation: String,
}

/// Result of a single validation check.
#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    check_name: String,
    // The owning report serializes this through its structured location contract.
    #[serde(skip)]
    native_location: Option<TopologyLocation>,
    pub severity: CheckSeverity,
    pub passed: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    stage: PipelineStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<Recommendation>,
}

impl CheckResult {
    fn pass(name: &str, stage: PipelineStage, message: impl Into<String>) -> Self {
        Self {
            check_name: name.to_string(),
            native_location: None,
            severity: CheckSeverity::Info,
            passed: true,
            message: message.into(),
            details: None,
            stage,
            recommendation: None,
        }
    }

    fn fail(
        name: &str,
        severity: CheckSeverity,
        stage: PipelineStage,
        message: impl Into<String>,
    ) -> Self {
        Self {
            check_name: name.to_string(),
            native_location: None,
            severity,
            passed: false,
            message: message.into(),
            details: None,
            stage,
            recommendation: None,
        }
    }

    /// A row as a sealed model stores it (the serialization of a `CheckResult`), read back. The
    /// location is not part of the serialization and is not restored.
    pub fn from_stored_row(row: &serde_json::Value) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Row {
            check_name: String,
            severity: CheckSeverity,
            passed: bool,
            message: String,
            #[serde(default)]
            details: Option<serde_json::Value>,
            stage: PipelineStage,
            #[serde(default)]
            recommendation: Option<Recommendation>,
        }
        let row = Row::deserialize(row)?;
        Ok(Self {
            check_name: row.check_name,
            native_location: None,
            severity: row.severity,
            passed: row.passed,
            message: row.message,
            details: row.details,
            stage: row.stage,
            recommendation: row.recommendation,
        })
    }

    /// Attach an exact location supplied by the validator, never parsed from text.
    pub fn with_native_location(mut self, location: TopologyLocation) -> Self {
        self.native_location = Some(location);
        self
    }

    /// Exact validator-owned location, if this logical check has one.
    pub fn native_location(&self) -> Option<&TopologyLocation> {
        self.native_location.as_ref()
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn with_recommendation(mut self, rec: Recommendation) -> Self {
        self.recommendation = Some(rec);
        self
    }

    /// Canonical owner-provided check identity.
    pub fn check_name(&self) -> &str {
        &self.check_name
    }

    /// Canonical pipeline stage owned by the check descriptor.
    pub const fn stage(&self) -> PipelineStage {
        self.stage
    }
}

/// Private, unfiltered exact count for one failed check identity.
///
/// This is report state rather than presentation metadata: bounded compact
/// samples and display filters must never change it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExactFailedCount {
    check_name: String,
    severity: CheckSeverity,
    count: u64,
}

/// Aggregated validation report.
#[derive(Debug, Clone, Serialize)]
pub struct ValidationReport {
    /// Visible check rows in presentation order.
    checks: Vec<CheckResult>,
    passed: bool,
    duration_ms: u64,
    summary: ReportSummary,
    /// Exact ordered substring filter applied to displayed checks and compact
    /// finding metadata. `None` means those collections are unfiltered;
    /// `summary`, `passed`, and `omitted_findings` always remain unfiltered.
    display_filter: Option<Vec<String>>,
    /// Exact findings not materialized in `checks` because the caller merged
    /// only a bounded display page.
    omitted_findings: u64,
    /// Exact metadata for repeated findings represented by compact groups.
    finding_groups: Vec<FindingGroupReport>,
    /// Exact counts by check and severity for every compact finding. When a
    /// display filter is applied this contains the exact selected subset,
    /// while `summary` and `passed` retain their full unfiltered semantics.
    finding_categories: Vec<FindingCategoryReport>,
    /// Exact failed counts across every report representation. This ledger is
    /// intentionally private and absent from the serialized presentation
    /// schema; use [`ValidationReport::exact_failed_check_count`] to query it.
    #[serde(skip)]
    exact_failed_counts: Vec<ExactFailedCount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ReportSummary {
    pub total: u64,
    pub passed: u64,
    pub failed_errors: u64,
    pub failed_warnings: u64,
    pub failed_informational: u64,
    pub grouped_findings: u64,
    pub owned_findings: u64,
}

/// Exact totals supplied by a compact finding producer.
///
/// Compact findings are failed checks; successful checks remain represented
/// by [`ReportSummary::passed`] and are created through [`ValidationReport::from_checks`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ExactFindingTotals {
    pub total: u64,
    pub failed_errors: u64,
    pub failed_warnings: u64,
    pub failed_informational: u64,
    pub grouped_findings: u64,
    pub owned_findings: u64,
}

/// Exact compact-finding count for one check and severity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FindingCategoryReport {
    pub check_name: String,
    pub severity: CheckSeverity,
    pub count: u64,
    pub first_sequence: u64,
}

/// Serializable metadata shared by an exact repeated-finding group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FindingGroupReport {
    pub group_id: u64,
    pub check_name: String,
    pub severity: CheckSeverity,
    pub count: u64,
    pub first_sequence: u64,
    pub evidence: FindingGroupEvidence,
}

pub use fabric_report_wire::{
    CableLengthEvidenceSource, FindingGroupEvidence, PerInstanceParameters, SwitchOrdinalSource,
};

/// Invalid or overflowing compact metadata supplied to a validation report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactFindingMergeError {
    ReportAlreadyFiltered,
    CountOverflow {
        field: &'static str,
    },
    InconsistentSeverityTotal {
        total: u64,
        classified: u64,
    },
    InconsistentRepresentationTotal {
        total: u64,
        represented: u64,
    },
    InconsistentDisplayedTotal {
        total: u64,
        displayed: u64,
        omitted: u64,
    },
    DisplayedCheckPassed {
        index: usize,
    },
    DisplayedSeverityExceedsExact {
        severity: CheckSeverity,
        displayed: u64,
        exact: u64,
    },
    DisplayedCategoryCountExceeded {
        check_name: String,
        severity: CheckSeverity,
        displayed: u64,
        categorized: u64,
    },
    EmptyFindingGroup {
        group_id: u64,
    },
    DuplicateFindingGroup {
        group_id: u64,
    },
    GroupFirstSequenceOutOfBounds {
        group_id: u64,
        first_sequence: u64,
        total: u64,
    },
    InconsistentGroupTotal {
        grouped_findings: u64,
        group_count: u64,
    },
    GroupSeverityExceedsExact {
        severity: CheckSeverity,
        grouped: u64,
        exact: u64,
    },
    GroupCategoryCountExceeded {
        check_name: String,
        severity: CheckSeverity,
        grouped: u64,
        categorized: u64,
    },
    EmptyFindingCategory {
        check_name: String,
        severity: CheckSeverity,
    },
    DuplicateFindingCategory {
        check_name: String,
        severity: CheckSeverity,
    },
    CategoryFirstSequenceOutOfBounds {
        check_name: String,
        severity: CheckSeverity,
        first_sequence: u64,
        total: u64,
    },
    InconsistentCategoryTotal {
        total: u64,
        category_count: u64,
    },
    CategorySeverityMismatch {
        severity: CheckSeverity,
        categorized: u64,
        exact: u64,
    },
    AllocationFailed {
        collection: &'static str,
    },
}

impl std::fmt::Display for CompactFindingMergeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReportAlreadyFiltered => write!(
                formatter,
                "validation report presentation is already filtered and cannot be changed"
            ),
            Self::CountOverflow { field } => write!(formatter, "compact finding {field} overflow"),
            Self::InconsistentSeverityTotal { total, classified } => write!(
                formatter,
                "compact severity counts total {classified}, expected {total}"
            ),
            Self::InconsistentRepresentationTotal { total, represented } => write!(
                formatter,
                "compact representation counts total {represented}, expected {total}"
            ),
            Self::InconsistentDisplayedTotal {
                total,
                displayed,
                omitted,
            } => write!(
                formatter,
                "compact page has {displayed} displayed and {omitted} omitted findings, expected {total} total"
            ),
            Self::DisplayedCheckPassed { index } => {
                write!(formatter, "compact displayed finding {index} is marked passed")
            }
            Self::DisplayedSeverityExceedsExact {
                severity,
                displayed,
                exact,
            } => write!(
                formatter,
                "compact page displays {displayed} {severity:?} findings, exceeding exact count {exact}"
            ),
            Self::DisplayedCategoryCountExceeded {
                check_name,
                severity,
                displayed,
                categorized,
            } => write!(
                formatter,
                "compact page displays {displayed} {check_name} {severity:?} findings, exceeding its exact category count {categorized}"
            ),
            Self::EmptyFindingGroup { group_id } => {
                write!(formatter, "compact finding group {group_id} has zero instances")
            }
            Self::DuplicateFindingGroup { group_id } => {
                write!(formatter, "compact finding group {group_id} is duplicated")
            }
            Self::GroupFirstSequenceOutOfBounds {
                group_id,
                first_sequence,
                total,
            } => write!(
                formatter,
                "compact finding group {group_id} starts at sequence {first_sequence}, outside total {total}"
            ),
            Self::InconsistentGroupTotal {
                grouped_findings,
                group_count,
            } => write!(
                formatter,
                "compact groups contain {group_count} findings, expected {grouped_findings}"
            ),
            Self::GroupSeverityExceedsExact {
                severity,
                grouped,
                exact,
            } => write!(
                formatter,
                "compact groups contain {grouped} {severity:?} findings, exceeding exact count {exact}"
            ),
            Self::GroupCategoryCountExceeded {
                check_name,
                severity,
                grouped,
                categorized,
            } => write!(
                formatter,
                "compact groups contain {grouped} {check_name} {severity:?} findings, exceeding its exact category count {categorized}"
            ),
            Self::EmptyFindingCategory {
                check_name,
                severity,
            } => write!(
                formatter,
                "compact finding category {check_name} {severity:?} has zero instances"
            ),
            Self::DuplicateFindingCategory {
                check_name,
                severity,
            } => write!(
                formatter,
                "compact finding category {check_name} {severity:?} is duplicated"
            ),
            Self::CategoryFirstSequenceOutOfBounds {
                check_name,
                severity,
                first_sequence,
                total,
            } => write!(
                formatter,
                "compact finding category {check_name} {severity:?} starts at sequence {first_sequence}, outside total {total}"
            ),
            Self::InconsistentCategoryTotal {
                total,
                category_count,
            } => write!(
                formatter,
                "compact categories contain {category_count} findings, expected {total}"
            ),
            Self::CategorySeverityMismatch {
                severity,
                categorized,
                exact,
            } => write!(
                formatter,
                "compact categories contain {categorized} {severity:?} findings, expected exact count {exact}"
            ),
            Self::AllocationFailed { collection } => {
                write!(formatter, "could not reserve compact {collection} storage")
            }
        }
    }
}

impl std::error::Error for CompactFindingMergeError {}

fn add_exact_failed_count(
    ledger: &mut Vec<ExactFailedCount>,
    check_name: &str,
    severity: CheckSeverity,
    count: u64,
) -> Result<(), CompactFindingMergeError> {
    if count == 0 {
        return Ok(());
    }
    if let Some(existing) = ledger
        .iter_mut()
        .find(|entry| entry.check_name == check_name && entry.severity == severity)
    {
        existing.count =
            existing
                .count
                .checked_add(count)
                .ok_or(CompactFindingMergeError::CountOverflow {
                    field: "exact failed-check ledger",
                })?;
        return Ok(());
    }

    ledger
        .try_reserve(1)
        .map_err(|_| CompactFindingMergeError::AllocationFailed {
            collection: "exact failed-check ledger",
        })?;
    ledger.push(ExactFailedCount {
        check_name: check_name.to_string(),
        severity,
        count,
    });
    Ok(())
}

impl ValidationReport {
    pub fn from_checks(checks: Vec<CheckResult>, duration_ms: u64) -> Self {
        let exact_count = |count: usize| {
            u64::try_from(count).expect("validation check count exceeds the u64 report contract")
        };
        let total = exact_count(checks.len());
        let passed_count = exact_count(checks.iter().filter(|c| c.passed).count());
        let failed_errors = exact_count(
            checks
                .iter()
                .filter(|c| !c.passed && c.severity == CheckSeverity::Error)
                .count(),
        );
        let failed_warnings = exact_count(
            checks
                .iter()
                .filter(|c| !c.passed && c.severity == CheckSeverity::Warning)
                .count(),
        );
        let failed_informational = exact_count(
            checks
                .iter()
                .filter(|c| !c.passed && c.severity == CheckSeverity::Info)
                .count(),
        );
        let passed = failed_errors == 0;
        let mut exact_failed_counts = Vec::new();
        for check in checks.iter().filter(|check| !check.passed) {
            add_exact_failed_count(
                &mut exact_failed_counts,
                &check.check_name,
                check.severity,
                1,
            )
            .expect("base validation checks exceed the exact failed-count ledger contract");
        }

        Self {
            checks,
            passed,
            duration_ms,
            summary: ReportSummary {
                total,
                passed: passed_count,
                failed_errors,
                failed_warnings,
                failed_informational,
                grouped_findings: 0,
                owned_findings: total,
            },
            display_filter: None,
            omitted_findings: 0,
            finding_groups: Vec::new(),
            finding_categories: Vec::new(),
            exact_failed_counts,
        }
    }

    /// Visible validation rows in presentation order.
    pub fn checks(&self) -> &[CheckResult] {
        &self.checks
    }

    /// Whether the complete, unfiltered report has no Error failures.
    pub fn passed(&self) -> bool {
        self.passed
    }

    /// End-to-end validation duration recorded by the composition root.
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// Replace only the observational duration; no finding invariant depends on it.
    pub fn set_duration_ms(&mut self, duration_ms: u64) {
        self.duration_ms = duration_ms;
    }

    /// Exact summary for the complete, unfiltered report.
    pub fn summary(&self) -> &ReportSummary {
        &self.summary
    }

    /// Ordered presentation filter, when destructive filtering has been applied.
    pub fn display_filter(&self) -> Option<&[String]> {
        self.display_filter.as_deref()
    }

    /// Exact number of findings outside the bounded visible page.
    pub fn omitted_findings(&self) -> u64 {
        self.omitted_findings
    }

    /// Visible exact repeated-finding groups.
    pub fn finding_groups(&self) -> &[FindingGroupReport] {
        &self.finding_groups
    }

    /// Visible exact finding counts by check identity and severity.
    pub fn finding_categories(&self) -> &[FindingCategoryReport] {
        &self.finding_categories
    }

    /// Append ordinary validation checks without discarding existing evidence.
    ///
    /// This is the lossless composition path for adding independently
    /// evaluated checks to a report. Compact categories, groups, and omitted
    /// counts remain attached to the report. The
    /// complete summary, verdict, owned-finding total, and exact failed-count
    /// ledger are updated transactionally.
    ///
    /// Presentation filtering is destructive and terminal, so a filtered
    /// report rejects further composition.
    pub fn append_checks_checked(
        &mut self,
        additional_checks: Vec<CheckResult>,
    ) -> Result<(), CompactFindingMergeError> {
        if self.display_filter.is_some() {
            return Err(CompactFindingMergeError::ReportAlreadyFiltered);
        }

        let checked_add = |left: u64, right: u64, field: &'static str| {
            left.checked_add(right)
                .ok_or(CompactFindingMergeError::CountOverflow { field })
        };
        let additional_total = u64::try_from(additional_checks.len()).map_err(|_| {
            CompactFindingMergeError::CountOverflow {
                field: "ordinary check total",
            }
        })?;
        let mut additional_passed = 0u64;
        let mut additional_errors = 0u64;
        let mut additional_warnings = 0u64;
        let mut additional_informational = 0u64;
        let ledger_capacity = self
            .exact_failed_counts
            .len()
            .checked_add(additional_checks.len())
            .ok_or(CompactFindingMergeError::CountOverflow {
                field: "exact failed-check ledger capacity",
            })?;
        let mut new_exact_failed_counts = Vec::new();
        new_exact_failed_counts
            .try_reserve(ledger_capacity)
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "exact failed-check ledger",
            })?;
        new_exact_failed_counts.extend(self.exact_failed_counts.iter().cloned());

        for check in &additional_checks {
            if check.passed {
                additional_passed =
                    checked_add(additional_passed, 1, "ordinary passed-check total")?;
                continue;
            }

            let severity_count = match check.severity {
                CheckSeverity::Error => &mut additional_errors,
                CheckSeverity::Warning => &mut additional_warnings,
                CheckSeverity::Info => &mut additional_informational,
            };
            *severity_count = checked_add(*severity_count, 1, "ordinary failed-check total")?;
            add_exact_failed_count(
                &mut new_exact_failed_counts,
                &check.check_name,
                check.severity,
                1,
            )?;
        }

        let new_summary = ReportSummary {
            total: checked_add(self.summary.total, additional_total, "report total")?,
            passed: checked_add(
                self.summary.passed,
                additional_passed,
                "report passed-check total",
            )?,
            failed_errors: checked_add(
                self.summary.failed_errors,
                additional_errors,
                "report error total",
            )?,
            failed_warnings: checked_add(
                self.summary.failed_warnings,
                additional_warnings,
                "report warning total",
            )?,
            failed_informational: checked_add(
                self.summary.failed_informational,
                additional_informational,
                "report informational total",
            )?,
            grouped_findings: self.summary.grouped_findings,
            owned_findings: checked_add(
                self.summary.owned_findings,
                additional_total,
                "report owned finding total",
            )?,
        };

        self.checks
            .try_reserve(additional_checks.len())
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "ordinary check",
            })?;
        self.checks.extend(additional_checks);
        self.passed = new_summary.failed_errors == 0;
        self.summary = new_summary;
        self.exact_failed_counts = new_exact_failed_counts;
        Ok(())
    }

    /// Return the exact failed-finding count for one check and severity.
    ///
    /// The private ledger sums ordinary findings with exact compact category
    /// totals. Compact displayed samples are already included in their
    /// category total and are therefore never counted again. Presentation
    /// filtering does not mutate the ledger.
    pub fn exact_failed_check_count(&self, check_name: &str, severity: CheckSeverity) -> u64 {
        self.exact_failed_counts
            .iter()
            .find(|entry| entry.check_name == check_name && entry.severity == severity)
            .map_or(0, |entry| entry.count)
    }

    /// Restrict report presentation while retaining its unfiltered verdict,
    /// summary, omitted count, and exact failed-count ledger.
    ///
    /// Filtering is destructive and terminal. A filtered report cannot be
    /// filtered again or accept additional compact findings because removed
    /// exact metadata cannot be reconstructed from the presentation.
    pub fn filter_presentation_checked(
        &mut self,
        filter_set: &[String],
    ) -> Result<(), CompactFindingMergeError> {
        if self.display_filter.is_some() {
            return Err(CompactFindingMergeError::ReportAlreadyFiltered);
        }
        let selected = |check_name: &str| {
            filter_set
                .iter()
                .any(|filter| check_name.contains(filter.as_str()))
        };
        self.checks.retain(|check| selected(&check.check_name));
        self.finding_groups
            .retain(|group| selected(&group.check_name));
        self.finding_categories
            .retain(|category| selected(&category.check_name));
        self.display_filter = Some(filter_set.to_vec());
        Ok(())
    }

    /// Merge one bounded display page while retaining exact full finding
    /// totals and group metadata.
    ///
    /// The displayed checks are appended to [`ValidationReport::checks`], but
    /// are not counted independently: `exact` already includes both displayed
    /// and omitted findings. All supplied metadata and every arithmetic update
    /// are validated before observable report fields are changed.
    pub fn merge_compact_findings_checked(
        &mut self,
        displayed_checks: Vec<CheckResult>,
        exact: ExactFindingTotals,
        omitted_findings: u64,
        finding_categories: Vec<FindingCategoryReport>,
        finding_groups: Vec<FindingGroupReport>,
    ) -> Result<(), CompactFindingMergeError> {
        if self.display_filter.is_some() {
            return Err(CompactFindingMergeError::ReportAlreadyFiltered);
        }

        fn checked_add(
            left: u64,
            right: u64,
            field: &'static str,
        ) -> Result<u64, CompactFindingMergeError> {
            left.checked_add(right)
                .ok_or(CompactFindingMergeError::CountOverflow { field })
        }

        fn ensure_at_most(
            severity: CheckSeverity,
            actual: u64,
            exact: &ExactFindingTotals,
            grouped: bool,
        ) -> Result<(), CompactFindingMergeError> {
            let expected = match severity {
                CheckSeverity::Error => exact.failed_errors,
                CheckSeverity::Warning => exact.failed_warnings,
                CheckSeverity::Info => exact.failed_informational,
            };
            if actual <= expected {
                Ok(())
            } else if grouped {
                Err(CompactFindingMergeError::GroupSeverityExceedsExact {
                    severity,
                    grouped: actual,
                    exact: expected,
                })
            } else {
                Err(CompactFindingMergeError::DisplayedSeverityExceedsExact {
                    severity,
                    displayed: actual,
                    exact: expected,
                })
            }
        }

        let classified = checked_add(
            checked_add(
                exact.failed_errors,
                exact.failed_warnings,
                "exact severity total",
            )?,
            exact.failed_informational,
            "exact severity total",
        )?;
        if classified != exact.total {
            return Err(CompactFindingMergeError::InconsistentSeverityTotal {
                total: exact.total,
                classified,
            });
        }

        let represented = checked_add(
            exact.grouped_findings,
            exact.owned_findings,
            "exact representation total",
        )?;
        if represented != exact.total {
            return Err(CompactFindingMergeError::InconsistentRepresentationTotal {
                total: exact.total,
                represented,
            });
        }

        let displayed = u64::try_from(displayed_checks.len()).map_err(|_| {
            CompactFindingMergeError::CountOverflow {
                field: "displayed finding count",
            }
        })?;
        let displayed_and_omitted = checked_add(
            displayed,
            omitted_findings,
            "displayed and omitted finding total",
        )?;
        if displayed_and_omitted != exact.total {
            return Err(CompactFindingMergeError::InconsistentDisplayedTotal {
                total: exact.total,
                displayed,
                omitted: omitted_findings,
            });
        }

        let mut displayed_errors = 0u64;
        let mut displayed_warnings = 0u64;
        let mut displayed_informational = 0u64;
        let mut displayed_key_counts = Vec::new();
        for (index, check) in displayed_checks.iter().enumerate() {
            if check.passed {
                return Err(CompactFindingMergeError::DisplayedCheckPassed { index });
            }
            let count = match check.severity {
                CheckSeverity::Error => &mut displayed_errors,
                CheckSeverity::Warning => &mut displayed_warnings,
                CheckSeverity::Info => &mut displayed_informational,
            };
            *count = checked_add(*count, 1, "displayed severity count")?;
            add_exact_failed_count(
                &mut displayed_key_counts,
                &check.check_name,
                check.severity,
                1,
            )?;
        }
        ensure_at_most(CheckSeverity::Error, displayed_errors, &exact, false)?;
        ensure_at_most(CheckSeverity::Warning, displayed_warnings, &exact, false)?;
        ensure_at_most(CheckSeverity::Info, displayed_informational, &exact, false)?;

        let severity_key = |severity| match severity {
            CheckSeverity::Error => 0u8,
            CheckSeverity::Warning => 1u8,
            CheckSeverity::Info => 2u8,
        };
        let mut category_keys = self
            .finding_categories
            .iter()
            .map(|category| (category.check_name.clone(), severity_key(category.severity)))
            .collect::<BTreeSet<_>>();
        let mut category_count = 0u64;
        let mut category_errors = 0u64;
        let mut category_warnings = 0u64;
        let mut category_informational = 0u64;
        for category in &finding_categories {
            if category.count == 0 {
                return Err(CompactFindingMergeError::EmptyFindingCategory {
                    check_name: category.check_name.clone(),
                    severity: category.severity,
                });
            }
            if !category_keys.insert((category.check_name.clone(), severity_key(category.severity)))
            {
                return Err(CompactFindingMergeError::DuplicateFindingCategory {
                    check_name: category.check_name.clone(),
                    severity: category.severity,
                });
            }
            if category.first_sequence >= exact.total {
                return Err(CompactFindingMergeError::CategoryFirstSequenceOutOfBounds {
                    check_name: category.check_name.clone(),
                    severity: category.severity,
                    first_sequence: category.first_sequence,
                    total: exact.total,
                });
            }
            category_count = checked_add(category_count, category.count, "finding category total")?;
            let severity_count = match category.severity {
                CheckSeverity::Error => &mut category_errors,
                CheckSeverity::Warning => &mut category_warnings,
                CheckSeverity::Info => &mut category_informational,
            };
            *severity_count = checked_add(
                *severity_count,
                category.count,
                "finding category severity total",
            )?;
        }
        if category_count != exact.total {
            return Err(CompactFindingMergeError::InconsistentCategoryTotal {
                total: exact.total,
                category_count,
            });
        }
        for (severity, categorized, expected) in [
            (CheckSeverity::Error, category_errors, exact.failed_errors),
            (
                CheckSeverity::Warning,
                category_warnings,
                exact.failed_warnings,
            ),
            (
                CheckSeverity::Info,
                category_informational,
                exact.failed_informational,
            ),
        ] {
            if categorized != expected {
                return Err(CompactFindingMergeError::CategorySeverityMismatch {
                    severity,
                    categorized,
                    exact: expected,
                });
            }
        }
        for displayed_key in &displayed_key_counts {
            let categorized = finding_categories
                .iter()
                .find(|category| {
                    category.check_name == displayed_key.check_name
                        && category.severity == displayed_key.severity
                })
                .map_or(0, |category| category.count);
            if displayed_key.count > categorized {
                return Err(CompactFindingMergeError::DisplayedCategoryCountExceeded {
                    check_name: displayed_key.check_name.clone(),
                    severity: displayed_key.severity,
                    displayed: displayed_key.count,
                    categorized,
                });
            }
        }

        let mut group_ids = self
            .finding_groups
            .iter()
            .map(|group| group.group_id)
            .collect::<BTreeSet<_>>();
        let mut group_count = 0u64;
        let mut grouped_errors = 0u64;
        let mut grouped_warnings = 0u64;
        let mut grouped_informational = 0u64;
        let mut grouped_key_counts = Vec::new();
        for group in &finding_groups {
            if group.count == 0 {
                return Err(CompactFindingMergeError::EmptyFindingGroup {
                    group_id: group.group_id,
                });
            }
            if !group_ids.insert(group.group_id) {
                return Err(CompactFindingMergeError::DuplicateFindingGroup {
                    group_id: group.group_id,
                });
            }
            if group.first_sequence >= exact.total {
                return Err(CompactFindingMergeError::GroupFirstSequenceOutOfBounds {
                    group_id: group.group_id,
                    first_sequence: group.first_sequence,
                    total: exact.total,
                });
            }
            group_count = checked_add(group_count, group.count, "finding group total")?;
            let severity_count = match group.severity {
                CheckSeverity::Error => &mut grouped_errors,
                CheckSeverity::Warning => &mut grouped_warnings,
                CheckSeverity::Info => &mut grouped_informational,
            };
            *severity_count =
                checked_add(*severity_count, group.count, "finding group severity total")?;
            add_exact_failed_count(
                &mut grouped_key_counts,
                &group.check_name,
                group.severity,
                group.count,
            )?;
        }
        if group_count != exact.grouped_findings {
            return Err(CompactFindingMergeError::InconsistentGroupTotal {
                grouped_findings: exact.grouped_findings,
                group_count,
            });
        }
        ensure_at_most(CheckSeverity::Error, grouped_errors, &exact, true)?;
        ensure_at_most(CheckSeverity::Warning, grouped_warnings, &exact, true)?;
        ensure_at_most(CheckSeverity::Info, grouped_informational, &exact, true)?;
        for grouped_key in &grouped_key_counts {
            let categorized = finding_categories
                .iter()
                .find(|category| {
                    category.check_name == grouped_key.check_name
                        && category.severity == grouped_key.severity
                })
                .map_or(0, |category| category.count);
            if grouped_key.count > categorized {
                return Err(CompactFindingMergeError::GroupCategoryCountExceeded {
                    check_name: grouped_key.check_name.clone(),
                    severity: grouped_key.severity,
                    grouped: grouped_key.count,
                    categorized,
                });
            }
        }

        let mut new_exact_failed_counts = Vec::new();
        new_exact_failed_counts
            .try_reserve(self.exact_failed_counts.len())
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "exact failed-check ledger",
            })?;
        new_exact_failed_counts.extend(self.exact_failed_counts.iter().cloned());
        for category in &finding_categories {
            add_exact_failed_count(
                &mut new_exact_failed_counts,
                &category.check_name,
                category.severity,
                category.count,
            )?;
        }

        let new_summary = ReportSummary {
            total: checked_add(self.summary.total, exact.total, "report total")?,
            passed: self.summary.passed,
            failed_errors: checked_add(
                self.summary.failed_errors,
                exact.failed_errors,
                "report error total",
            )?,
            failed_warnings: checked_add(
                self.summary.failed_warnings,
                exact.failed_warnings,
                "report warning total",
            )?,
            failed_informational: checked_add(
                self.summary.failed_informational,
                exact.failed_informational,
                "report informational total",
            )?,
            grouped_findings: checked_add(
                self.summary.grouped_findings,
                exact.grouped_findings,
                "report grouped finding total",
            )?,
            owned_findings: checked_add(
                self.summary.owned_findings,
                exact.owned_findings,
                "report owned finding total",
            )?,
        };
        let new_omitted = checked_add(
            self.omitted_findings,
            omitted_findings,
            "report omitted finding total",
        )?;

        self.checks
            .try_reserve(displayed_checks.len())
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "displayed finding",
            })?;
        self.finding_groups
            .try_reserve(finding_groups.len())
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "finding group",
            })?;
        self.finding_categories
            .try_reserve(finding_categories.len())
            .map_err(|_| CompactFindingMergeError::AllocationFailed {
                collection: "finding category",
            })?;

        self.summary = new_summary;
        self.passed = self.passed && exact.failed_errors == 0;
        self.omitted_findings = new_omitted;
        self.exact_failed_counts = new_exact_failed_counts;
        self.checks.extend(displayed_checks);
        self.finding_groups.extend(finding_groups);
        self.finding_categories.extend(finding_categories);
        Ok(())
    }
}

/// Context for graph-stage validation.
pub struct GraphContext<'a> {
    pub graph: &'a fabric_graph::FabricGraph,
}

fn enforce_check_descriptor(descriptor: CheckDescriptor, result: CheckResult) -> CheckResult {
    if result.check_name == descriptor.name() && result.stage == descriptor.stage() {
        return result;
    }

    let actual_name = result.check_name;
    let actual_stage = result.stage;
    descriptor
        .fail(
            CheckSeverity::Error,
            "check implementation violated its canonical descriptor contract",
        )
        .with_details(serde_json::json!({
            "expected": {
                "check_name": descriptor.name(),
                "stage": descriptor.stage(),
            },
            "actual": {
                "check_name": actual_name,
                "stage": actual_stage,
            },
        }))
}

#[cfg(feature = "graph")]
fn prepared_graph_failure(error: crate::graph::PreparedGraphBindingError) -> Vec<CheckResult> {
    vec![PREPARED_TIER_FACTS_CHECK
        .fail(
            CheckSeverity::Error,
            format!("exact graph tier facts unavailable: {error}"),
        )
        .with_details(serde_json::json!({
            "prepared_graph_error": error.to_string(),
        }))]
}

pub fn run_graph_checks(checks: &[Box<dyn GraphCheck>], ctx: &GraphContext) -> Vec<CheckResult> {
    #[cfg(feature = "graph")]
    {
        let facts = match crate::graph::PreparedGraphTierFacts::build(ctx.graph) {
            Ok(facts) => facts,
            Err(error) => return prepared_graph_failure(error),
        };
        let results = checks
            .iter()
            .map(|check| {
                enforce_check_descriptor(
                    check.descriptor(),
                    check.check_with_tier_facts(ctx, &facts),
                )
            })
            .collect();
        return match facts.ensure_graph(ctx.graph) {
            Ok(()) => results,
            Err(error) => prepared_graph_failure(error),
        };
    }
    #[cfg(not(feature = "graph"))]
    {
        checks
            .iter()
            .map(|check| enforce_check_descriptor(check.descriptor(), check.check(ctx)))
            .collect()
    }
}

/// Run graph checks with caller-prepared component and tier projections.
///
/// The exact graph borrow must be shared by both projections. A mismatch
/// fails closed instead of consulting any hash- or pointer-keyed cache.
#[cfg(feature = "graph")]
pub fn run_graph_checks_with_prepared_tiers(
    checks: &[Box<dyn GraphCheck>],
    components: &fabric_analysis::StaticComponentIndex<'_>,
    facts: &crate::graph::PreparedGraphTierFacts<'_>,
) -> Result<Vec<CheckResult>, crate::graph::PreparedGraphBindingError> {
    facts.ensure_graph(components.graph())?;
    let results = checks
        .iter()
        .map(|check| {
            enforce_check_descriptor(check.descriptor(), check.check_prepared(components, facts))
        })
        .collect();
    facts.ensure_graph(components.graph())?;
    Ok(results)
}

/// Run graph checks with one caller-prepared component projection and one
/// internally prepared tier aggregation.
#[cfg(feature = "graph")]
pub fn run_graph_checks_prepared(
    checks: &[Box<dyn GraphCheck>],
    components: &fabric_analysis::StaticComponentIndex<'_>,
) -> Vec<CheckResult> {
    let facts = match crate::graph::PreparedGraphTierFacts::build(components.graph()) {
        Ok(facts) => facts,
        Err(error) => return prepared_graph_failure(error),
    };
    match run_graph_checks_with_prepared_tiers(checks, components, &facts) {
        Ok(results) => results,
        Err(error) => prepared_graph_failure(error),
    }
}

fn validate_all_with_graph_results(
    graph_checks: &[Box<dyn GraphCheck>],
    graph_results: impl FnOnce(&[Box<dyn GraphCheck>]) -> Vec<CheckResult>,
) -> ValidationReport {
    let t0 = Instant::now();
    let results = graph_results(graph_checks);
    ValidationReport::from_checks(results, t0.elapsed().as_millis() as u64)
}

/// Run the graph validation pipeline and produce a report.
pub fn validate_all(
    graph_checks: &[Box<dyn GraphCheck>],
    graph_ctx: Option<&GraphContext>,
) -> ValidationReport {
    validate_all_with_graph_results(graph_checks, |checks| {
        graph_ctx
            .map(|ctx| run_graph_checks(checks, ctx))
            .unwrap_or_default()
    })
}

/// Run the graph validation pipeline with one graph-bound component index.
///
/// Component-aware checks reuse the supplied exact projection. Checks with
/// different semantics, such as Tarjan bridge detection, retain their own
/// algorithm through [`GraphCheck::check_prepared`].
#[cfg(feature = "graph")]
pub fn validate_all_prepared(
    graph_checks: &[Box<dyn GraphCheck>],
    components: Option<&fabric_analysis::StaticComponentIndex<'_>>,
) -> ValidationReport {
    validate_all_with_graph_results(graph_checks, |checks| {
        components
            .map(|components| run_graph_checks_prepared(checks, components))
            .unwrap_or_default()
    })
}

// --- Check traits --------------------------------------------------------

pub trait GraphCheck: Send + Sync {
    fn descriptor(&self) -> CheckDescriptor;

    fn check(&self, ctx: &GraphContext) -> CheckResult;

    /// Reuse one exact graph-bound lane/tier aggregation when supported.
    #[cfg(feature = "graph")]
    fn check_with_tier_facts(
        &self,
        ctx: &GraphContext,
        _facts: &crate::graph::PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        self.check(ctx)
    }

    /// Use caller-prepared graph facts when this check supports them.
    ///
    /// Checks without a component-index implementation retain their existing
    /// algorithm through this default, including the independent Tarjan pass
    /// used for bridge detection.
    #[cfg(feature = "graph")]
    fn check_prepared(
        &self,
        components: &fabric_analysis::StaticComponentIndex<'_>,
        facts: &crate::graph::PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        self.check_with_tier_facts(
            &GraphContext {
                graph: components.graph(),
            },
            facts,
        )
    }
}

#[cfg(test)]
mod report_query_tests {
    use super::*;

    #[test]
    fn ordinary_failed_check_count_uses_complete_base_checks() {
        let report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "intent.top_tier_oversub",
                CheckSeverity::Warning,
                PipelineStage::Intent,
                "ordinary warning",
            )],
            0,
        );

        assert_eq!(
            report.exact_failed_check_count("intent.top_tier_oversub", CheckSeverity::Warning),
            1,
        );
    }

    #[test]
    fn appending_ordinary_checks_preserves_compact_evidence() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::pass(
                "intent.base",
                PipelineStage::Intent,
                "base pass",
            )],
            17,
        );
        report
            .merge_compact_findings_checked(
                vec![
                    CheckResult::fail(
                        "verify.omitted_error",
                        CheckSeverity::Error,
                        PipelineStage::Graph,
                        "displayed compact Error",
                    ),
                    CheckResult::fail(
                        "verify.shared_warning",
                        CheckSeverity::Warning,
                        PipelineStage::Graph,
                        "displayed compact warning",
                    ),
                ],
                ExactFindingTotals {
                    total: 3,
                    failed_errors: 2,
                    failed_warnings: 1,
                    failed_informational: 0,
                    grouped_findings: 1,
                    owned_findings: 2,
                },
                1,
                vec![
                    FindingCategoryReport {
                        check_name: "verify.omitted_error".to_string(),
                        severity: CheckSeverity::Error,
                        count: 2,
                        first_sequence: 0,
                    },
                    FindingCategoryReport {
                        check_name: "verify.shared_warning".to_string(),
                        severity: CheckSeverity::Warning,
                        count: 1,
                        first_sequence: 2,
                    },
                ],
                vec![FindingGroupReport {
                    group_id: 41,
                    check_name: "verify.shared_warning".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 1,
                    first_sequence: 2,
                    evidence: FindingGroupEvidence::CableLengthExceeded {
                        source: CableLengthEvidenceSource::ExactConnectorOrdinal,
                    },
                }],
            )
            .expect("construct compact report");
        let categories = report.finding_categories().to_vec();
        let groups = report.finding_groups().to_vec();
        let serialized_keys = serde_json::to_value(&report)
            .expect("serialize pre-append report")
            .as_object()
            .expect("report serializes as an object")
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();

        report
            .append_checks_checked(vec![
                CheckResult::pass("graph.extra_pass", PipelineStage::Graph, "extra pass"),
                CheckResult::fail(
                    "verify.shared_warning",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "ordinary warning sharing a compact identity",
                ),
                CheckResult::fail(
                    "graph.extra_error",
                    CheckSeverity::Error,
                    PipelineStage::Graph,
                    "extra Error",
                ),
            ])
            .expect("append ordinary checks without rebuilding the report");

        assert_eq!(report.duration_ms(), 17);
        assert_eq!(report.omitted_findings(), 1);
        assert_eq!(report.finding_categories(), categories);
        assert_eq!(report.finding_groups(), groups);
        assert_eq!(
            report.exact_failed_check_count("verify.shared_warning", CheckSeverity::Warning),
            2,
            "ordinary and compact counts sharing an identity must sum exactly",
        );
        assert_eq!(
            report.exact_failed_check_count("graph.extra_error", CheckSeverity::Error),
            1,
        );
        assert_eq!(
            report.summary(),
            &ReportSummary {
                total: 7,
                passed: 2,
                failed_errors: 3,
                failed_warnings: 2,
                failed_informational: 0,
                grouped_findings: 1,
                owned_findings: 6,
            },
        );
        assert!(!report.passed());
        assert_eq!(
            report
                .checks()
                .iter()
                .map(|check| check.check_name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "intent.base",
                "verify.omitted_error",
                "verify.shared_warning",
                "graph.extra_pass",
                "verify.shared_warning",
                "graph.extra_error",
            ],
            "composition may append evidence but must not reorder existing evidence",
        );
        let appended_keys = serde_json::to_value(&report)
            .expect("serialize appended report")
            .as_object()
            .expect("report serializes as an object")
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        assert_eq!(
            appended_keys, serialized_keys,
            "lossless composition must not change the serialized report schema",
        );
        assert!(!appended_keys.contains("exact_failed_counts"));
    }

    #[test]
    fn appending_to_a_filtered_report_is_rejected_without_mutation() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "intent.existing",
                CheckSeverity::Warning,
                PipelineStage::Intent,
                "ordinary warning",
            )],
            3,
        );
        report
            .filter_presentation_checked(&["intent.missing".to_string()])
            .expect("apply terminal presentation filter");
        let before = serde_json::to_value(&report).expect("serialize filtered report");
        let exact_before =
            report.exact_failed_check_count("intent.existing", CheckSeverity::Warning);

        let result = report.append_checks_checked(vec![CheckResult::fail(
            "intent.added",
            CheckSeverity::Error,
            PipelineStage::Intent,
            "must not be added",
        )]);

        assert_eq!(result, Err(CompactFindingMergeError::ReportAlreadyFiltered));
        assert_eq!(
            serde_json::to_value(&report).expect("serialize rejected report"),
            before,
        );
        assert_eq!(
            report.exact_failed_check_count("intent.existing", CheckSeverity::Warning),
            exact_before,
        );
        assert_eq!(
            report.exact_failed_check_count("intent.added", CheckSeverity::Error),
            0,
        );
    }

    #[test]
    fn appended_error_updates_the_complete_verdict() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::pass(
                "intent.base",
                PipelineStage::Intent,
                "base pass",
            )],
            0,
        );
        report
            .append_checks_checked(vec![
                CheckResult::pass("graph.pass", PipelineStage::Graph, "graph pass"),
                CheckResult::fail(
                    "graph.warning",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "warning",
                ),
            ])
            .expect("append nonblocking ordinary checks");
        assert!(report.passed());

        report
            .append_checks_checked(vec![CheckResult::fail(
                "graph.error",
                CheckSeverity::Error,
                PipelineStage::Graph,
                "Error",
            )])
            .expect("append blocking ordinary check");

        assert!(!report.passed());
        assert_eq!(
            report.summary(),
            &ReportSummary {
                total: 4,
                passed: 2,
                failed_errors: 1,
                failed_warnings: 1,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 4,
            },
        );
        assert_eq!(
            report.exact_failed_check_count("graph.error", CheckSeverity::Error),
            1,
        );
    }

    #[test]
    fn failed_append_is_transactional_for_visible_rows_and_exact_ledger() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "intent.existing",
                CheckSeverity::Warning,
                PipelineStage::Intent,
                "ordinary warning",
            )],
            0,
        );
        report.summary.total = u64::MAX;
        let before = serde_json::to_value(&report).expect("serialize pre-overflow report");
        let existing_exact =
            report.exact_failed_check_count("intent.existing", CheckSeverity::Warning);

        let result = report.append_checks_checked(vec![CheckResult::fail(
            "intent.new",
            CheckSeverity::Error,
            PipelineStage::Intent,
            "would overflow report total",
        )]);

        assert_eq!(
            result,
            Err(CompactFindingMergeError::CountOverflow {
                field: "report total",
            }),
        );
        assert_eq!(
            serde_json::to_value(&report).expect("serialize rejected append"),
            before,
        );
        assert_eq!(
            report.exact_failed_check_count("intent.existing", CheckSeverity::Warning),
            existing_exact,
        );
        assert_eq!(
            report.exact_failed_check_count("intent.new", CheckSeverity::Error),
            0,
        );
    }

    #[test]
    fn compact_category_count_owns_displayed_and_omitted_findings() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        report
            .merge_compact_findings_checked(
                vec![CheckResult::fail(
                    "verify.CableLengthFeasibility",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "display sample",
                )],
                ExactFindingTotals {
                    total: 3,
                    failed_errors: 0,
                    failed_warnings: 3,
                    failed_informational: 0,
                    grouped_findings: 0,
                    owned_findings: 3,
                },
                2,
                vec![FindingCategoryReport {
                    check_name: "verify.CableLengthFeasibility".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 3,
                    first_sequence: 0,
                }],
                Vec::new(),
            )
            .expect("construct compact report");

        assert_eq!(
            report
                .exact_failed_check_count("verify.CableLengthFeasibility", CheckSeverity::Warning),
            3,
            "the displayed sample must not be counted again beside its exact category"
        );
    }

    #[test]
    fn mixed_ordinary_and_compact_counts_sum_without_display_sample_duplication() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "verify.shared_warning",
                CheckSeverity::Warning,
                PipelineStage::Graph,
                "ordinary warning",
            )],
            0,
        );
        report
            .merge_compact_findings_checked(
                vec![CheckResult::fail(
                    "verify.shared_warning",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "compact display sample",
                )],
                ExactFindingTotals {
                    total: 3,
                    failed_errors: 0,
                    failed_warnings: 3,
                    failed_informational: 0,
                    grouped_findings: 0,
                    owned_findings: 3,
                },
                2,
                vec![FindingCategoryReport {
                    check_name: "verify.shared_warning".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 3,
                    first_sequence: 0,
                }],
                Vec::new(),
            )
            .expect("merge compact findings sharing an ordinary check key");

        assert_eq!(report.summary().failed_warnings, 4);
        assert_eq!(
            report.exact_failed_check_count("verify.shared_warning", CheckSeverity::Warning),
            4,
            "one ordinary finding plus three exact compact findings must be counted; the displayed compact sample is already included in the compact category",
        );
    }

    #[test]
    fn presentation_filter_preserves_unfiltered_exact_count_ledger() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        report
            .merge_compact_findings_checked(
                vec![CheckResult::fail(
                    "verify.hidden_warning",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "compact display sample",
                )],
                ExactFindingTotals {
                    total: 3,
                    failed_errors: 0,
                    failed_warnings: 3,
                    failed_informational: 0,
                    grouped_findings: 0,
                    owned_findings: 3,
                },
                2,
                vec![FindingCategoryReport {
                    check_name: "verify.hidden_warning".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 3,
                    first_sequence: 0,
                }],
                Vec::new(),
            )
            .expect("construct compact report");

        report
            .filter_presentation_checked(&["graph.no_partitions".to_string()])
            .expect("apply first presentation filter");

        assert!(report.checks().is_empty());
        assert!(report.finding_categories().is_empty());
        assert_eq!(
            report.exact_failed_check_count("verify.hidden_warning", CheckSeverity::Warning),
            3,
            "presentation filtering must not erase the exact unfiltered count",
        );
    }

    #[test]
    fn displayed_key_must_be_covered_by_an_exact_category() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        let result = report.merge_compact_findings_checked(
            vec![CheckResult::fail(
                "verify.displayed",
                CheckSeverity::Warning,
                PipelineStage::Graph,
                "display sample",
            )],
            ExactFindingTotals {
                total: 1,
                failed_errors: 0,
                failed_warnings: 1,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 1,
            },
            0,
            vec![FindingCategoryReport {
                check_name: "verify.different_category".to_string(),
                severity: CheckSeverity::Warning,
                count: 1,
                first_sequence: 0,
            }],
            Vec::new(),
        );

        assert_eq!(
            result,
            Err(CompactFindingMergeError::DisplayedCategoryCountExceeded {
                check_name: "verify.displayed".to_string(),
                severity: CheckSeverity::Warning,
                displayed: 1,
                categorized: 0,
            })
        );
    }

    #[test]
    fn displayed_key_cannot_overdraw_its_exact_category() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        let result = report.merge_compact_findings_checked(
            vec![
                CheckResult::fail(
                    "verify.displayed",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "first display sample",
                ),
                CheckResult::fail(
                    "verify.displayed",
                    CheckSeverity::Warning,
                    PipelineStage::Graph,
                    "second display sample",
                ),
            ],
            ExactFindingTotals {
                total: 2,
                failed_errors: 0,
                failed_warnings: 2,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 2,
            },
            0,
            vec![
                FindingCategoryReport {
                    check_name: "verify.displayed".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 1,
                    first_sequence: 0,
                },
                FindingCategoryReport {
                    check_name: "verify.compensating".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 1,
                    first_sequence: 1,
                },
            ],
            Vec::new(),
        );

        assert_eq!(
            result,
            Err(CompactFindingMergeError::DisplayedCategoryCountExceeded {
                check_name: "verify.displayed".to_string(),
                severity: CheckSeverity::Warning,
                displayed: 2,
                categorized: 1,
            })
        );
    }

    #[test]
    fn group_key_must_be_covered_by_an_exact_category() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        let result = report.merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 1,
                failed_errors: 0,
                failed_warnings: 1,
                failed_informational: 0,
                grouped_findings: 1,
                owned_findings: 0,
            },
            1,
            vec![FindingCategoryReport {
                check_name: "verify.category".to_string(),
                severity: CheckSeverity::Warning,
                count: 1,
                first_sequence: 0,
            }],
            vec![FindingGroupReport {
                group_id: 7,
                check_name: "verify.different_group".to_string(),
                severity: CheckSeverity::Warning,
                count: 1,
                first_sequence: 0,
                evidence: FindingGroupEvidence::CableLengthExceeded {
                    source: CableLengthEvidenceSource::ExactConnectorOrdinal,
                },
            }],
        );

        assert_eq!(
            result,
            Err(CompactFindingMergeError::GroupCategoryCountExceeded {
                check_name: "verify.different_group".to_string(),
                severity: CheckSeverity::Warning,
                grouped: 1,
                categorized: 0,
            })
        );
    }

    #[test]
    fn group_key_cannot_overdraw_its_exact_category() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        let result = report.merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 2,
                failed_errors: 0,
                failed_warnings: 2,
                failed_informational: 0,
                grouped_findings: 2,
                owned_findings: 0,
            },
            2,
            vec![
                FindingCategoryReport {
                    check_name: "verify.grouped".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 1,
                    first_sequence: 0,
                },
                FindingCategoryReport {
                    check_name: "verify.compensating".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 1,
                    first_sequence: 1,
                },
            ],
            vec![FindingGroupReport {
                group_id: 9,
                check_name: "verify.grouped".to_string(),
                severity: CheckSeverity::Warning,
                count: 2,
                first_sequence: 0,
                evidence: FindingGroupEvidence::CableLengthExceeded {
                    source: CableLengthEvidenceSource::ExactConnectorOrdinal,
                },
            }],
        );

        assert_eq!(
            result,
            Err(CompactFindingMergeError::GroupCategoryCountExceeded {
                check_name: "verify.grouped".to_string(),
                severity: CheckSeverity::Warning,
                grouped: 2,
                categorized: 1,
            })
        );
    }

    #[test]
    fn group_key_may_cover_a_subset_of_its_exact_category() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        report
            .merge_compact_findings_checked(
                Vec::new(),
                ExactFindingTotals {
                    total: 3,
                    failed_errors: 0,
                    failed_warnings: 3,
                    failed_informational: 0,
                    grouped_findings: 2,
                    owned_findings: 1,
                },
                3,
                vec![FindingCategoryReport {
                    check_name: "verify.shared".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 3,
                    first_sequence: 0,
                }],
                vec![FindingGroupReport {
                    group_id: 8,
                    check_name: "verify.shared".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 2,
                    first_sequence: 0,
                    evidence: FindingGroupEvidence::CableLengthExceeded {
                        source: CableLengthEvidenceSource::ExactConnectorOrdinal,
                    },
                }],
            )
            .expect("groups may compact only a subset of a category");
    }

    #[test]
    fn presentation_filter_is_terminal_for_compact_merges() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "intent.existing",
                CheckSeverity::Warning,
                PipelineStage::Intent,
                "ordinary warning",
            )],
            0,
        );
        report
            .filter_presentation_checked(&["intent.existing".to_string()])
            .expect("apply first presentation filter");

        let result = report.merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 1,
                failed_errors: 0,
                failed_warnings: 1,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 1,
            },
            1,
            vec![FindingCategoryReport {
                check_name: "verify.new".to_string(),
                severity: CheckSeverity::Warning,
                count: 1,
                first_sequence: 0,
            }],
            Vec::new(),
        );

        assert_eq!(result, Err(CompactFindingMergeError::ReportAlreadyFiltered));
        assert_eq!(
            report.exact_failed_check_count("verify.new", CheckSeverity::Warning),
            0,
            "a rejected merge must leave the exact ledger unchanged"
        );
    }

    #[test]
    fn presentation_filter_cannot_be_applied_twice() {
        let mut report = ValidationReport::from_checks(
            vec![CheckResult::fail(
                "intent.existing",
                CheckSeverity::Warning,
                PipelineStage::Intent,
                "ordinary warning",
            )],
            0,
        );
        report
            .filter_presentation_checked(&["intent.missing".to_string()])
            .expect("apply first presentation filter");
        let original_filter = report.display_filter().unwrap().to_vec();

        let result = report.filter_presentation_checked(&["intent.existing".to_string()]);

        assert_eq!(result, Err(CompactFindingMergeError::ReportAlreadyFiltered));
        assert_eq!(
            report.display_filter(),
            Some(original_filter.as_slice()),
            "a rejected broader filter must retain its original presentation contract"
        );
    }
}
