//! Validation from a sealed term model (RT-ARCH-833 piece R6).
//!
//! Report evidence is independently derived from normalized records before display.
pub(crate) mod bridges;
pub(crate) mod cable_reach;
pub(crate) mod degree;
pub(crate) mod failure_checks;
pub(crate) mod placement;

use anyhow::Result;
use fabric_engine::model_store::StoredModel;

/// Verify the connector row independently when the saved cable population
/// supports the physical contact fold.
pub(crate) fn check_saved_mating(stored: &StoredModel) -> Result<Vec<String>> {
    let Some(checks) = fabric_engine::build::power_budget::saved_mating_checks(stored)? else {
        return Ok(Vec::new());
    };
    let name = fabric_validate::conductor_checks::CONNECTOR_MATING_CHECK.name();
    let names = checks
        .iter()
        .map(|check| check.check_name().to_owned())
        .collect();
    compare_saved_check(stored, name, checks)?;
    Ok(names)
}

/// Verify delivered power voltage/direction and required-terminal wiring.
pub(crate) fn check_saved_power_terminals(stored: &StoredModel) -> Result<Vec<String>> {
    use fabric_validate::conductor_checks::{
        POWER_LINK_COMPATIBILITY_CHECK, POWER_LOAD_SOURCED_CHECK,
    };
    let Some(checks) = fabric_engine::build::power_budget::saved_power_terminal_checks(stored)?
    else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    for name in [
        POWER_LINK_COMPATIBILITY_CHECK.name(),
        POWER_LOAD_SOURCED_CHECK.name(),
    ] {
        let selected: Vec<_> = checks
            .iter()
            .filter(|check| check.check_name() == name)
            .cloned()
            .collect();
        if !selected.is_empty() {
            names.push(name.to_owned());
        }
        compare_saved_check(stored, name, selected)?;
    }
    Ok(names)
}

pub(crate) fn check_saved_downstream_power(stored: &StoredModel) -> Result<Option<String>> {
    let Some(checks) = fabric_engine::build::power_budget::saved_downstream_power_checks(stored)?
    else {
        return Ok(None);
    };
    let name = fabric_validate::conductor_checks::DOWNSTREAM_POWER_BUDGET_CHECK.name();
    let present = !checks.is_empty();
    compare_saved_check(stored, name, checks)?;
    Ok(present.then(|| name.to_owned()))
}

pub(crate) fn check_saved_power_budget_policy(
    stored: &StoredModel,
) -> Result<Option<Vec<fabric_model::power::PowerBudgetDisclosure>>> {
    let Some((disclosures, checks)) =
        crate::term_certificate::rederive_power_budget_evidence(stored)?
    else {
        return Ok(None);
    };
    let name = fabric_verify::producer_checks::POWER_BUDGET_NEAR_CAP_CHECK.name();
    compare_saved_check(stored, name, checks)?;
    Ok(Some(disclosures))
}

fn compare_saved_check(
    stored: &StoredModel,
    name: &str,
    checks: Vec<fabric_validate::CheckResult>,
) -> Result<()> {
    let recorded: Vec<_> = stored
        .checks
        .iter()
        .filter(|row| row["check_name"] == name)
        .cloned()
        .collect();
    hold_stored_to_recomputed(
        &recorded,
        &fabric_validate::ValidationReport::from_checks(checks, 0),
    )
}

pub(crate) fn check_saved_reachability(stored: &StoredModel) -> Result<Vec<String>> {
    let checks = crate::term_certificate::rederive_reachability(stored)?;
    let names: Vec<_> = checks
        .iter()
        .map(|row| row.check_name().to_owned())
        .collect();
    let recorded: Vec<_> = stored
        .checks
        .iter()
        .filter(|record| {
            names
                .iter()
                .any(|name| record["check_name"] == name.as_str())
        })
        .cloned()
        .collect();
    let report = fabric_validate::ValidationReport::from_checks(checks, 0);
    hold_stored_to_recomputed(&recorded, &report)?;
    Ok(names)
}

/// The rows the build stored against the rows recomputed now: the same checks, in the same order,
/// each with the same fields. The stored rows are the serialization of the build's report and the
/// recomputed ones are serialized the same way, so the comparison is of values, row by row.
///
/// Relation (RT-ARCH-833 piece R6): the build composes its design rows from the summaries of the
/// terms and the recomputation runs the flat path's checks on the graph of the flat view; the two
/// are the same rows (`validate_recomputes_the_checks_the_build_decided` holds this on the small
/// designs, and the 200MW test on the 200MW). No row of the stored report lacks a recomputed
/// counterpart, and none carries a duration. A disagreement is refused by the name of the first
/// check that differs.
pub(crate) fn hold_stored_to_recomputed(
    stored: &[serde_json::Value],
    recomputed: &fabric_validate::ValidationReport,
) -> Result<()> {
    let recomputed: Vec<serde_json::Value> = recomputed
        .checks()
        .iter()
        .map(serde_json::to_value)
        .collect::<std::result::Result<_, _>>()?;
    let name = |row: &serde_json::Value| row["check_name"].as_str().unwrap_or("?").to_owned();
    for (index, (stored, recomputed)) in stored.iter().zip(&recomputed).enumerate() {
        if stored == recomputed {
            continue;
        }
        let (stored_name, recomputed_name) = (name(stored), name(recomputed));
        if stored_name != recomputed_name {
            anyhow::bail!(
                "the stored checks of this model are not the checks recomputed from it: row \
                 {index} is {stored_name} in the stored report and {recomputed_name} recomputed"
            );
        }
        let fields: Vec<&str> = ["severity", "passed", "message", "details", "stage"]
            .into_iter()
            .filter(|field| stored.get(field) != recomputed.get(field))
            .collect();
        anyhow::bail!(
            "the stored check {stored_name} of this model differs from the check recomputed from \
             it ({} differ): the model was not sealed with the checks it decides",
            fields.join(", ")
        );
    }
    if stored.len() != recomputed.len() {
        let (longer, side) = if stored.len() > recomputed.len() {
            (stored, "stored but not recomputed")
        } else {
            (&recomputed[..], "recomputed but not stored")
        };
        let shorter = stored.len().min(recomputed.len());
        let extra: Vec<String> = longer[shorter..].iter().map(name).collect();
        anyhow::bail!(
            "the stored checks of this model are not the checks recomputed from it: {} checks are \
             stored and {} recomputed; {side}: {}",
            stored.len(),
            recomputed.len(),
            extra.join(", ")
        );
    }
    Ok(())
}
