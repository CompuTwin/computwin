use super::*;

pub(crate) fn parse_check_filter(checks_filter: Option<&str>) -> Option<Vec<String>> {
    checks_filter.map(|s| {
        s.split(',')
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect()
    })
}

/// Canonical descriptors for every check the production CLI can emit.
///
/// This is intentionally not inferred from one validation result:
/// parameterized and fail-only checks can be absent from a passing run.
fn known_check_descriptors() -> impl Iterator<Item = fabric_validate::CheckDescriptor> {
    fabric_validate::production_check_descriptors()
        .chain(fabric_verify::production_check_descriptors())
}

pub(super) fn known_check_names() -> impl Iterator<Item = &'static str> {
    known_check_descriptors()
        .map(|descriptor| descriptor.name())
        .chain(std::iter::once("validate.rederivation"))
}

#[cfg(test)]
pub(super) fn opt_in_fabric_n_minus_1_requested(filter_set: Option<&[String]>) -> bool {
    filter_set.is_some_and(|names| {
        names.iter().any(|name| {
            name == fabric_validate::graph::FabricOnlyNMinus1Resilience::DESCRIPTOR.name()
        })
    })
}

#[cfg(test)]
pub(super) fn opt_in_fabric_n_minus_1_per_nic_requested(filter_set: Option<&[String]>) -> bool {
    filter_set.is_some_and(|names| {
        names.iter().any(|name| {
            name == fabric_validate::graph::FabricOnlyNMinus1PerNicResilience::DESCRIPTOR.name()
        })
    })
}

/// Validate that every requested `--checks` name matches at least one known
/// check name (using the same substring match `apply_check_filter` uses for
/// display filtering). A name that matches nothing is almost certainly a
/// typo, and previously produced a silently empty, vacuously-passing report.
pub(crate) fn validate_check_filter_names(filter_set: &[String]) -> Result<()> {
    let known_check_names = known_check_names().collect::<Vec<_>>();
    let opt_in_names = super::validate_term::graph_only_checks();
    let opt_in_name = opt_in_names.join(", ");
    for name in filter_set {
        // These potentially expensive exact checks are selected only by their
        // full identity. Broad presentation filters must not trigger them.
        if opt_in_names.contains(&name.as_str()) {
            continue;
        }
        let matches_known = known_check_names
            .iter()
            .any(|known| known.contains(name.as_str()));
        if !matches_known {
            anyhow::bail!(
                "unknown check name '{}'; valid check names are: {}",
                name,
                format!("{}, {opt_in_name}", known_check_names.join(", ")),
            );
        }
    }
    Ok(())
}

/// Validate warning-denial targets against exact registry names.
///
/// Unlike `--checks`, warning denial is a verdict policy rather than a
/// substring display filter. Requiring the full name prevents a broad token
/// such as `verify.` from unexpectedly turning every diagnostic warning into a
/// hard failure.
pub(super) fn validate_warning_denial_names(denied_check_names: &[String]) -> Result<()> {
    let known_check_names = known_check_names().collect::<Vec<_>>();
    let opt_in_names = super::validate_term::graph_only_checks();
    let mut seen = BTreeSet::new();
    for name in denied_check_names {
        anyhow::ensure!(
            known_check_names.iter().any(|known| known == name)
                || opt_in_names.contains(&name.as_str()),
            "unknown warning-denial check name '{}'; exact valid check names are: {}, {}",
            name,
            known_check_names.join(", "),
            opt_in_names.join(", "),
        );
        anyhow::ensure!(
            seen.insert(name),
            "duplicate warning-denial check name '{}'",
            name,
        );
    }
    Ok(())
}

#[cfg(test)]
mod check_registry_tests {
    use super::*;

    #[test]
    fn composed_production_registry_is_unique_and_owner_backed() {
        let descriptors = known_check_descriptors().collect::<Vec<_>>();
        let names = descriptors
            .iter()
            .map(|descriptor| descriptor.name())
            .collect::<BTreeSet<_>>();

        assert_eq!(descriptors.len(), 33);
        assert_eq!(
            descriptors.len(),
            names.len(),
            "check owners must not publish duplicate production identities"
        );
        for descriptor in fabric_validate::production_check_descriptors()
            .chain(fabric_verify::production_check_descriptors())
        {
            assert!(names.contains(descriptor.name()));
        }
        assert!(names.contains("graph.prepared_tier_facts"));
    }

    #[test]
    fn non_production_owner_checks_are_not_vacuous_cli_targets() {
        let names = known_check_names().collect::<BTreeSet<_>>();
        assert!(!names.contains("C7:NicCoverageGraph"));
        // RT-ARCH-772: no production suite runs a path-length bound check.
        assert!(!names.contains("graph.path_length_bound"));
    }
}

/// Evaluate an opt-in warning policy through the report's exact count contract.
pub(super) fn evaluate_warning_denial(
    report: &fabric_validate::ValidationReport,
    denied_check_names: &[String],
) -> Result<WarningDenialOutcome> {
    validate_warning_denial_names(denied_check_names)?;
    let mut violations = Vec::new();
    for name in denied_check_names {
        let count = report.exact_failed_check_count(name, fabric_validate::CheckSeverity::Warning);
        if count > 0 {
            violations.push(DeniedWarningViolation {
                check_name: name.clone(),
                count,
            });
        }
    }
    Ok(WarningDenialOutcome {
        denied_check_names: denied_check_names.to_vec(),
        policy_satisfied: violations.is_empty(),
        violations,
    })
}

pub(super) fn print_warning_denial(outcome: &WarningDenialOutcome) {
    println!(
        "Warning denial: checks={}, policy_satisfied={}",
        outcome.denied_check_names.join(", "),
        outcome.policy_satisfied,
    );
    for violation in &outcome.violations {
        println!(
            "  DENIED {}: {} failed warning finding(s)",
            violation.check_name, violation.count,
        );
    }
}

#[cfg(test)]
mod warning_denial_tests {
    use super::*;
    use fabric_validate::{
        CheckSeverity, ExactFindingTotals, FindingCategoryReport, ValidationReport,
    };

    #[test]
    fn exact_compact_warning_is_denied_when_every_instance_is_omitted() {
        let mut report = ValidationReport::from_checks(Vec::new(), 0);
        report
            .merge_compact_findings_checked(
                Vec::new(),
                ExactFindingTotals {
                    total: 384,
                    failed_errors: 0,
                    failed_warnings: 384,
                    failed_informational: 0,
                    grouped_findings: 0,
                    owned_findings: 384,
                },
                384,
                vec![FindingCategoryReport {
                    check_name: "verify.CableLengthFeasibility".to_string(),
                    severity: CheckSeverity::Warning,
                    count: 384,
                    first_sequence: 0,
                }],
                Vec::new(),
            )
            .expect("construct an exact all-omitted compact report");

        let outcome =
            evaluate_warning_denial(&report, &["verify.CableLengthFeasibility".to_string()])
                .expect("evaluate exact warning denial");

        assert!(!outcome.policy_satisfied);
        assert_eq!(
            outcome.violations,
            vec![DeniedWarningViolation {
                check_name: "verify.CableLengthFeasibility".to_string(),
                count: 384,
            }]
        );
    }

    #[test]
    fn ordinary_warning_uses_the_complete_unbounded_check_collection() {
        let report = ValidationReport::from_checks(
            vec![fabric_validate::graph::NoBridges::DESCRIPTOR
                .fail(CheckSeverity::Warning, "fixture warning")],
            0,
        );

        let outcome = evaluate_warning_denial(&report, &["graph.no_bridges".to_string()])
            .expect("evaluate ordinary warning denial");

        assert_eq!(outcome.violations[0].count, 1);
        assert!(!outcome.policy_satisfied);
    }

    #[test]
    fn warning_denial_requires_an_exact_known_name() {
        let report = ValidationReport::from_checks(Vec::new(), 0);
        let error = evaluate_warning_denial(&report, &["verify.".to_string()])
            .expect_err("substring warning denial must fail closed");
        assert!(error
            .to_string()
            .contains("unknown warning-denial check name"));
    }
}

/// Filter a validation report's displayed checks to the requested names.
///
/// `passed` and `summary` always reflect the FULL, unfiltered report. Ordinary
/// filters change only presentation; the exact fabric-only N-1 identity also
/// opts that bounded check into the complete report before this function.
/// Thus `--checks` cannot turn a failing validation into a passing one, and
/// unknown names are rejected rather than silently matching nothing.
pub(crate) fn apply_check_filter(
    mut report: fabric_validate::ValidationReport,
    filter_set: Option<&[String]>,
) -> Result<fabric_validate::ValidationReport> {
    let Some(filter_set) = filter_set else {
        return Ok(report);
    };
    validate_check_filter_names(filter_set)?;
    let presentation_filter = filter_set.to_vec();
    report
        .filter_presentation_checked(&presentation_filter)
        .context("validation report presentation was already filtered")?;
    Ok(report)
}
