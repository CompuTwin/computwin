//! Checks over what the producer accepted beside its own validation
//! (RT-ARCH-765): plane contract violations accepted with
//! `RT_CONTRACT_SEVERITY warning`, and power budgets above the reporting
//! threshold of their cap. Each is a failed Warning row, so the summary
//! counts it and `--deny-warning` can select it. A design that declares
//! plane contracts or power budgets and has neither gets one passing row
//! per check, so its result is visible; a design that declares neither gets
//! no row.

use crate::{CheckDescriptor, CheckResult, CheckSeverity, PipelineStage};
use fabric_model::disclosures::ProducerDisclosures;
use fabric_model::{isolation::IsolationFinding, power::PowerBudgetDisclosure};

/// Identity of the accepted isolation findings check.
pub const ISOLATION_INDEPENDENCE_CHECK: CheckDescriptor =
    CheckDescriptor::new("verify.IsolationIndependence", PipelineStage::Structure);

/// Identity of the power near-cap check.
pub const POWER_BUDGET_NEAR_CAP_CHECK: CheckDescriptor =
    CheckDescriptor::new("verify.PowerBudgetNearCap", PipelineStage::Structure);

fn finding_details(finding: &IsolationFinding) -> serde_json::Value {
    let mut details = serde_json::json!({
        "contract": finding.contract,
        "severity": finding.severity,
        "kind": finding.kind.as_str(),
        "planes": finding.planes,
    });
    for (key, value) in [
        ("element", &finding.element),
        ("element_kind", &finding.element_kind),
        ("parent", &finding.parent),
        ("link", &finding.link),
        ("from_port", &finding.from_port),
        ("expected_port", &finding.expected_port),
        ("actual_port", &finding.actual_port),
    ] {
        if let Some(value) = value {
            details[key] = serde_json::json!(value);
        }
    }
    for (key, values) in [
        ("via", &finding.via),
        ("ports", &finding.ports),
        ("assembly", &finding.assembly),
    ] {
        if !values.is_empty() {
            details[key] = serde_json::json!(values);
        }
    }
    details
}

/// The rows for one producer's disclosures.
pub fn producer_checks(producer: &ProducerDisclosures) -> Vec<CheckResult> {
    let mut rows = Vec::new();
    if producer.isolation_findings.is_empty() {
        if !producer.isolation_contracts.is_empty() {
            rows.push(ISOLATION_INDEPENDENCE_CHECK.pass(format!(
                "{} plane contract(s) hold: {}",
                producer.isolation_contracts.len(),
                producer.isolation_contracts.join(", ")
            )));
        }
    } else {
        rows.extend(producer.isolation_findings.iter().map(|finding| {
            ISOLATION_INDEPENDENCE_CHECK
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "{} {}: {}",
                        if finding.kind.is_wiring() {
                            "wiring rule"
                        } else {
                            "plane contract"
                        },
                        finding.contract,
                        finding.message
                    ),
                )
                .with_details(finding_details(finding))
        }));
    }
    rows.extend(power_budget_checks(&producer.power_budgets, true));
    rows
}

fn power_budget_checks(budgets: &[PowerBudgetDisclosure], counted: bool) -> Vec<CheckResult> {
    let Some(first) = budgets.first() else {
        return Vec::new();
    };
    let near: Vec<_> = budgets.iter().filter(|budget| budget.near_cap).collect();
    if near.is_empty() {
        let count = if counted {
            budgets
                .iter()
                .map(|budget| u128::from(budget.placements))
                .sum()
        } else {
            budgets.len() as u128
        };
        return vec![POWER_BUDGET_NEAR_CAP_CHECK.pass(format!(
            "{count} power budget(s) at or below {}% of cap",
            first.near_cap_threshold_percent
        ))];
    }
    near.into_iter()
        .map(|budget| {
            let mut row = budget.clone();
            if !counted {
                row.placements = 1;
            }
            POWER_BUDGET_NEAR_CAP_CHECK
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "power budget {} uses {}.{}% of its cap, above {}%",
                        budget.scope,
                        budget.percent_of_cap_tenths / 10,
                        budget.percent_of_cap_tenths % 10,
                        budget.near_cap_threshold_percent
                    ),
                )
                .with_details(serde_json::to_value(row).expect("budget row serializes"))
        })
        .collect()
}

/// Earlier archives counted assessment rows and omitted warning multiplicity.
/// Recognize that encoding only when every stored power check exactly matches
/// the legacy form of the independently checked budget families.
pub fn legacy_power_budget_checks(
    recorded: &[serde_json::Value],
    budgets: &[PowerBudgetDisclosure],
) -> serde_json::Result<Option<Vec<CheckResult>>> {
    if !budgets.iter().any(|budget| budget.placements > 1) {
        return Ok(None);
    }
    let expected = power_budget_checks(budgets, false);
    let mut actual = recorded
        .iter()
        .filter(|row| row["check_name"] == POWER_BUDGET_NEAR_CAP_CHECK.name());
    for row in &expected {
        if actual.next() != Some(&serde_json::to_value(row)?) {
            return Ok(None);
        }
    }
    Ok(actual.next().is_none().then_some(expected))
}
