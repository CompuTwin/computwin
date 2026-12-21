use fabric_validate::{
    CableLengthEvidenceSource, CheckDescriptor, CheckResult, CheckSeverity,
    CompactFindingMergeError, ExactFindingTotals, FindingCategoryReport, FindingGroupEvidence,
    FindingGroupReport, PerInstanceParameters, PipelineStage, ReportSummary, SwitchOrdinalSource,
    ValidationReport,
};

fn displayed_finding(name: &'static str, severity: CheckSeverity) -> CheckResult {
    CheckDescriptor::new(name, PipelineStage::Graph).fail(severity, "displayed finding")
}

fn category(
    name: &str,
    severity: CheckSeverity,
    count: u64,
    first_sequence: u64,
) -> FindingCategoryReport {
    FindingCategoryReport {
        check_name: name.into(),
        severity,
        count,
        first_sequence,
    }
}

#[test]
fn from_checks_retains_legacy_behavior_with_exact_u64_counters() {
    let report = ValidationReport::from_checks(
        vec![
            CheckDescriptor::new("pass", PipelineStage::Intent).pass("passed"),
            displayed_finding("error", CheckSeverity::Error),
            displayed_finding("warning", CheckSeverity::Warning),
            displayed_finding("info", CheckSeverity::Info),
        ],
        17,
    );

    assert_eq!(report.checks().len(), 4);
    assert!(!report.passed());
    assert_eq!(report.duration_ms(), 17);
    assert_eq!(report.display_filter(), None);
    assert_eq!(report.omitted_findings(), 0);
    assert!(report.finding_groups().is_empty());
    assert_eq!(
        report.summary(),
        &ReportSummary {
            total: 4,
            passed: 1,
            failed_errors: 1,
            failed_warnings: 1,
            failed_informational: 1,
            grouped_findings: 0,
            owned_findings: 4,
        }
    );
}

#[test]
fn displayed_page_cannot_hide_an_exact_error() {
    let mut report = ValidationReport::from_checks(Vec::new(), 5);
    let group = FindingGroupReport {
        group_id: 7,
        check_name: "graph.oversubscription".into(),
        severity: CheckSeverity::Info,
        count: 9_999,
        first_sequence: 0,
        evidence: FindingGroupEvidence::UnderSubscribed {
            source: SwitchOrdinalSource::ExactSwitchOrdinal,
            parameters: PerInstanceParameters::ReconstructedPerInstance,
        },
    };

    report
        .merge_compact_findings_checked(
            vec![displayed_finding(
                "graph.oversubscription",
                CheckSeverity::Info,
            )],
            ExactFindingTotals {
                total: 10_000,
                failed_errors: 1,
                failed_warnings: 0,
                failed_informational: 9_999,
                grouped_findings: 9_999,
                owned_findings: 1,
            },
            9_999,
            vec![
                category("graph.oversubscription", CheckSeverity::Info, 9_999, 0),
                category("graph.radix", CheckSeverity::Error, 1, 9_999),
            ],
            vec![group.clone()],
        )
        .expect("merge exact compact findings");

    assert_eq!(report.checks().len(), 1, "only the displayed page is owned");
    assert_eq!(report.omitted_findings(), 9_999);
    assert_eq!(report.finding_groups(), &[group]);
    assert_eq!(report.finding_categories().len(), 2);
    assert_eq!(report.summary().total, 10_000);
    assert_eq!(report.summary().failed_errors, 1);
    assert_eq!(report.summary().failed_informational, 9_999);
    assert_eq!(report.summary().grouped_findings, 9_999);
    assert_eq!(report.summary().owned_findings, 1);
    assert!(
        !report.passed(),
        "an omitted exact error must fail the report"
    );
}

#[test]
fn checked_merge_preserves_full_u64_totals_without_allocating_rows() {
    let mut report = ValidationReport::from_checks(Vec::new(), 0);
    report
        .merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: u64::MAX,
                failed_errors: u64::MAX,
                failed_warnings: 0,
                failed_informational: 0,
                grouped_findings: u64::MAX,
                owned_findings: 0,
            },
            u64::MAX,
            vec![category("scale.exact", CheckSeverity::Error, u64::MAX, 0)],
            vec![FindingGroupReport {
                group_id: 1,
                check_name: "scale.exact".into(),
                severity: CheckSeverity::Error,
                count: u64::MAX,
                first_sequence: 0,
                evidence: FindingGroupEvidence::CableLengthExceeded {
                    source: CableLengthEvidenceSource::ExactConnectionOrdinal,
                },
            }],
        )
        .expect("u64 totals are metadata, not row allocations");

    assert_eq!(report.summary().total, u64::MAX);
    assert_eq!(report.summary().failed_errors, u64::MAX);
    assert_eq!(report.omitted_findings(), u64::MAX);
    assert!(report.checks().is_empty());
    assert!(!report.passed());
}

#[test]
fn inconsistent_page_metadata_is_rejected_before_mutation() {
    let mut report = ValidationReport::from_checks(Vec::new(), 0);
    let before = serde_json::to_value(&report).unwrap();
    let error = report
        .merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 1,
                failed_errors: 1,
                failed_warnings: 0,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 1,
            },
            0,
            vec![category("owned.error", CheckSeverity::Error, 1, 0)],
            Vec::new(),
        )
        .expect_err("displayed plus omitted must equal the exact total");

    assert!(matches!(
        error,
        CompactFindingMergeError::InconsistentDisplayedTotal { .. }
    ));
    assert_eq!(serde_json::to_value(&report).unwrap(), before);
}

#[test]
fn exact_categories_must_cover_every_finding_by_check_and_severity() {
    let mut report = ValidationReport::from_checks(Vec::new(), 0);
    let before = serde_json::to_value(&report).unwrap();
    let error = report
        .merge_compact_findings_checked(
            Vec::new(),
            ExactFindingTotals {
                total: 60,
                failed_errors: 40,
                failed_warnings: 20,
                failed_informational: 0,
                grouped_findings: 0,
                owned_findings: 60,
            },
            60,
            vec![category("verify.RadixMatch", CheckSeverity::Error, 39, 0)],
            Vec::new(),
        )
        .expect_err("category metadata must classify every exact finding");

    assert!(matches!(
        error,
        CompactFindingMergeError::InconsistentCategoryTotal { .. }
            | CompactFindingMergeError::CategorySeverityMismatch { .. }
    ));
    assert_eq!(serde_json::to_value(&report).unwrap(), before);
}
