//! Native producer for the lossless `computwin.validation-report/v1` wire.
//!
//! The codec lives in the dependency-light `fabric-report-wire` crate so that
//! The shared decoder is re-exported here.

pub use fabric_report_wire::*;

use crate::{CheckSeverity, ValidationReport};

impl From<CheckSeverity> for WireSeverity {
    fn from(severity: CheckSeverity) -> Self {
        match severity {
            CheckSeverity::Error => Self::Error,
            CheckSeverity::Warning => Self::Warning,
            CheckSeverity::Info => Self::Info,
        }
    }
}

impl ValidationReport {
    /// Export exact report metadata and the run's verdict in the current
    /// lossless wire contract.
    ///
    /// `authority` and `warning_denial` are the run's policy outcomes; the
    /// exported `passed` is the one verdict: the checks passed and both
    /// policies are satisfied.
    ///
    /// The export is checked with the decoder's semantic rules, so a report
    /// whose group evidence disagrees with its classification fails here
    /// rather than at a consumer.
    pub fn to_lossless_wire(
        &self,
        authority: AuthorityWire,
        warning_denial: Option<WarningDenialWire>,
    ) -> Result<ValidationReportWire, ReportWireError> {
        let s = self.summary();
        let checks_passed = self.passed();
        let passed = checks_passed
            && authority.policy_satisfied
            && warning_denial
                .as_ref()
                .is_none_or(|denial| denial.policy_satisfied);
        let wire = ValidationReportWire {
            schema: VALIDATION_REPORT_WIRE_SCHEMA.to_owned(),
            passed,
            checks_passed,
            authority,
            warning_denial,
            duration_ms: WireU64(self.duration_ms()),
            summary: ReportSummaryWire {
                total: WireU64(s.total),
                passed: WireU64(s.passed),
                failed_errors: WireU64(s.failed_errors),
                failed_warnings: WireU64(s.failed_warnings),
                failed_informational: WireU64(s.failed_informational),
                grouped_findings: WireU64(s.grouped_findings),
                owned_findings: WireU64(s.owned_findings),
            },
            display_filter: self.display_filter().map(<[String]>::to_vec),
            omitted_findings: WireU64(self.omitted_findings()),
            finding_categories: self
                .finding_categories()
                .iter()
                .map(|category| FindingCategoryWire {
                    check_name: category.check_name.clone(),
                    severity: category.severity.into(),
                    count: WireU64(category.count),
                    first_sequence: WireU64(category.first_sequence),
                })
                .collect(),
            finding_groups: self
                .finding_groups()
                .iter()
                .map(|group| FindingGroupWire {
                    group_id: WireU64(group.group_id),
                    check_name: group.check_name.clone(),
                    severity: group.severity.into(),
                    count: WireU64(group.count),
                    first_sequence: WireU64(group.first_sequence),
                    evidence: group.evidence,
                })
                .collect(),
        };
        wire.check()?;
        Ok(wire)
    }
}
