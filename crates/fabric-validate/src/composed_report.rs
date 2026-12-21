//! Composed design validation reports shared by the physical compiler, saved readers,
//! and flat verification suites.

use anyhow::{Context, Result};
use std::sync::Arc;

use crate::invariant_descriptors::InvariantViolation;
use crate::{CheckResult, CheckSeverity, ReportSummary, TopologyLocation, ValidationReport};

/// Preserve the formal invariant owner's identity and error severity.
pub fn adapt_formal_invariant_violation(violation: &InvariantViolation) -> CheckResult {
    violation
        .descriptor()
        .fail(CheckSeverity::Error, &violation.message)
}

/// A single native logical check, including its complete owner-produced details.
#[derive(Debug, Clone)]
pub struct SequencedCheck {
    pub sequence: u64,
    pub check: CheckResult,
    /// Structured location supplied by the verifier. Base checks retain
    /// their own details; no location is inferred from their display strings.
    pub native_location: Option<TopologyLocation>,
}

/// In-process position bound to one live native report. This is not an MCP token.
#[derive(Debug, Clone)]
pub struct DesignReportCursor {
    owner: std::sync::Weak<()>,
    offset: u64,
}

/// A bounded contiguous page of the complete logical ledger.
#[derive(Debug)]
pub struct DesignReportPage {
    pub items: Vec<SequencedCheck>,
    pub next: Option<DesignReportCursor>,
}

/// Complete report available while its native indexes remain alive.
///
/// Every logical occurrence has one unique sequence and preserves its native
/// details. The caller supplies page limits and must enforce byte, time and
/// memory bounds.
pub struct DesignValidationReport {
    base: ValidationReport,
    summary: ReportSummary,
    identity: Arc<()>,
}

impl DesignValidationReport {
    pub fn new(base: ValidationReport) -> Self {
        let summary = *base.summary();
        Self {
            base,
            summary,
            identity: Arc::new(()),
        }
    }

    /// Exact totals over all checks, independent of which pages are rendered.
    pub fn summary(&self) -> &ReportSummary {
        &self.summary
    }

    /// Whether native checks found no errors. This does not establish authority.
    pub fn checks_passed(&self) -> bool {
        self.summary.failed_errors == 0
    }

    /// Read a contiguous page without filtering or grouping away native details.
    /// Cursors can be replayed with another positive page size in the same report.
    /// A cursor from a different report is rejected, including after its owner dies.
    pub fn page(
        &mut self,
        cursor: Option<DesignReportCursor>,
        limit: usize,
    ) -> Result<DesignReportPage> {
        anyhow::ensure!(limit > 0, "report page limit must be positive");
        let offset = match cursor {
            Some(cursor) => {
                anyhow::ensure!(
                    cursor.owner.ptr_eq(&Arc::downgrade(&self.identity)),
                    "cursor belongs to a different native report"
                );
                anyhow::ensure!(
                    cursor.offset < self.summary.total,
                    "report cursor exceeds ledger"
                );
                cursor.offset
            }
            None => 0,
        };
        let count = (self.summary.total - offset).min(limit as u64) as usize;
        let mut items = Vec::new();
        items
            .try_reserve(count)
            .context("failed to reserve native report page")?;
        let start = usize::try_from(offset).context("report offset exceeds address space")?;
        for (i, check) in self.base.checks()[start..start + count].iter().enumerate() {
            items.push(SequencedCheck {
                sequence: offset + i as u64,
                check: check.clone(),
                native_location: check.native_location().cloned(),
            });
        }
        anyhow::ensure!(
            items.len() == count,
            "native finding page disagrees with exact totals"
        );
        let next_offset = offset + items.len() as u64;
        let next = (next_offset < self.summary.total).then(|| DesignReportCursor {
            owner: Arc::downgrade(&self.identity),
            offset: next_offset,
        });
        Ok(DesignReportPage { items, next })
    }

    /// Consume this report into the native presentation envelope.
    pub fn into_display_report(self) -> Result<ValidationReport> {
        anyhow::ensure!(
            *self.base.summary() == self.summary,
            "presentation changed the complete validation ledger"
        );
        Ok(self.base)
    }
}

/// The design rows of a design that is not expanded, from their summaries: the five graph rows in
/// the order of `production_graph_checks_for`, then, as `with_design_validation` appends them,
/// the cable reach row, the placement row when the design has one, and the producer disclosure
/// checks. The invariant and conductor rows are not here: the caller has passed them by the
/// composed checks that stand for them.
pub fn composed_design_report(
    summaries: &fabric_analysis::check_summary::DesignSummaries,
    producer: &fabric_model::disclosures::ProducerDisclosures,
) -> Result<DesignValidationReport> {
    composed_design_report_with_violations(summaries, producer, &[])
}

/// [`composed_design_report`] for a design with violated invariants: each is a failed row after the
/// five graph rows, where `with_design_validation` appends the invariant findings (RT-ARCH-966).
pub fn composed_design_report_with_violations(
    summaries: &fabric_analysis::check_summary::DesignSummaries,
    producer: &fabric_model::disclosures::ProducerDisclosures,
    violations: &[InvariantViolation],
) -> Result<DesignValidationReport> {
    composed_design_report_with_conductors(summaries, producer, violations, &[])
}

/// The full report of a physical or term build, including the electrical checks composed by its producer.
pub fn composed_design_report_with_conductors(
    summaries: &fabric_analysis::check_summary::DesignSummaries,
    producer: &fabric_model::disclosures::ProducerDisclosures,
    violations: &[InvariantViolation],
    conductors: &[CheckResult],
) -> Result<DesignValidationReport> {
    use crate::graph::{
        word_no_bridges, word_no_partitions, word_reachability, word_uniform_degree,
    };
    let checks = vec![
        word_reachability(&summaries.full_mesh),
        word_reachability(&summaries.fabric_only),
        word_no_partitions(&summaries.partitions),
        word_no_bridges(&summaries.bridges),
        word_uniform_degree(&summaries.degree),
    ];
    let mut report = ValidationReport::from_checks(checks, 0);
    report
        .append_checks_checked(
            violations
                .iter()
                .map(adapt_formal_invariant_violation)
                .collect(),
        )
        .context("failed to append FabricDef invariant findings")?;
    report
        .append_checks_checked(conductors.to_vec())
        .context("failed to append conductor findings")?;
    let reach =
        crate::structure_cable_diagnostics::summarize_composed_cable_reach(&summaries.cable_reach);
    report
        .append_checks_checked(vec![
            crate::structure_cable_diagnostics::word_cable_length_feasibility(&reach),
        ])
        .context("failed to append cable reach finding")?;
    if let Some(finding) =
        crate::placement_diagnostics::word_rack_placement_coverage(&summaries.placement)
    {
        report
            .append_checks_checked(vec![finding])
            .context("failed to append rack placement coverage finding")?;
    }
    report
        .append_checks_checked(crate::producer_checks::producer_checks(producer))
        .context("failed to append producer disclosure checks")?;
    Ok(DesignValidationReport::new(report))
}
