//! CLI entry points into [`fabric_engine::model_store::physical`], supplying the CLI's
//! inventory-observation reader and Lean survivability checker hooks.
use anyhow::Result;
use fabric_engine::model_store::{physical, Seal};
use fabric_model::optical::ConstraintMode;
use std::path::Path;

pub(crate) use physical::{BuiltArchive, FailedChecks};

fn cli_hooks() -> physical::ArchiveHooks<'static> {
    physical::ArchiveHooks {
        project_inventory: Some(&crate::inventory::project),
        certify_survivability: Some(&crate::survivability::certify),
        ..Default::default()
    }
}

pub(crate) fn build_archive(
    path: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    emit_evidence: bool,
) -> Result<BuiltArchive> {
    physical::build_archive_with(path, directory, constraints, emit_evidence, cli_hooks())
}

pub(crate) fn rebuild_matching(
    source: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    expected: &Seal,
) -> Result<Seal> {
    physical::rebuild_matching_with(source, directory, constraints, expected, cli_hooks())
}

pub(crate) fn rebuild_matching_saved(
    source: &Path,
    directory: &Path,
    constraints: ConstraintMode,
    expected: &Seal,
    stored: &fabric_engine::model_store::StoredModel,
) -> Result<Seal> {
    use anyhow::Context;
    let saved_order: Option<Vec<String>> = stored
        .producer
        .get("elaboration_input_order")
        .map(|value| serde_json::from_value(value.clone()).context("elaboration input order"))
        .transpose()?;
    let mut hooks = cli_hooks();
    if let Some(order) = saved_order.as_deref() {
        hooks.saved_sources = Some((&stored.sources, order));
    }
    physical::rebuild_matching_with(source, directory, constraints, expected, hooks)
}
