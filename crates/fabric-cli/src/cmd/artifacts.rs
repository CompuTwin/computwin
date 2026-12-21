use super::*;

/// Render construction artifacts and work orders into one manifest-bound
/// artifact set. This writes files only; it changes no physical, desired or
/// observed state, and its audit row says exactly that.
pub(crate) fn cmd_render_artifacts(
    workspace_path: &PathBuf,
    output: &PathBuf,
    dry_run: bool,
    authority_policy: AuthorityPolicy,
) -> Result<()> {
    let authority = construction_egress_authority(authority_policy, "render-artifacts")?;
    info!("Rendering artifacts from {:?}", workspace_path);
    let start = Instant::now();

    let ws = Workspace::open(workspace_path).context("Failed to open workspace")?;

    let desired = ws.load_desired()?;

    // Only an approved plan that still matches the current desired state,
    // observed snapshot and policy may drive work orders (RT-ARCH-035).
    let validated = ws
        .load_operational_plan()
        .context("Failed to load latest reconciliation plan")?;
    let plan = validated.as_ref().map(|validated| validated.plan());
    let drift_classification = match plan {
        Some(plan) => change_aware_drift_classification(&ws, plan)?,
        None => None,
    };

    if let Some(plan) = plan {
        println!("Rendering artifacts for plan from {}", plan.generated_at);
        println!(
            "  {} missing, {} unexpected, {} conflicts, {} stale",
            plan.summary.missing,
            plan.summary.unexpected,
            plan.summary.conflicts,
            plan.summary.stale,
        );
    } else {
        println!("No reconciliation plan found. Rendering artifacts from desired state only.");
    }

    let options = ArtifactOptions {
        cable_schedule: true,
        bom: true,
        labels: true,
        face_sheets: true,
        // RT-ARCH-767: always requested, so a set rendered before a plan
        // was approved records that its work orders were due.
        work_orders: true,
    };
    // RT-ARCH-771: the dry-run renders the same set and runs commit's
    // read-only checks, so it lists exactly the files the run writes and
    // refuses what the run refuses.
    let prepared = prepare_export(
        &desired,
        ArtifactExport {
            command: "render-artifacts",
            options: &options,
            manufacturing: false,
            anchor_source: None,
            plan: validated.as_ref(),
            classification: drift_classification.as_ref(),
            pricing: None,
            caller_files: vec![egress_authority_metadata_file(authority)?],
            stage_parent: stage_parent_of(output),
        },
    )
    .context("Failed to render artifacts")?;

    if dry_run {
        prepared
            .preflight(output)
            .context("Failed to render artifacts")?;
        println!("\n[DRY RUN] Would render artifacts to {}", output.display());
        let paths = prepared.relative_paths();
        println!("[DRY RUN] Would write {} files:", paths.len());
        for path in &paths {
            println!("  {path}");
        }
        if let Some(reason) = prepared.work_orders_not_written() {
            println!("[DRY RUN] No work orders: {reason}");
        }
        // Count the same labeled rows that will be written to work_orders.csv.
        if paths.iter().any(|path| path == "work_orders.csv") {
            let groups = prepared.work_order_counts()?;
            let total: usize = groups.values().sum();
            println!("[DRY RUN] {total} work orders:");
            for ((action, reason), count) in groups {
                println!("  {count} {action} orders ({reason})");
            }
            if let Some(planned) = drift_classification.as_ref() {
                println!("  HEAD-desired change: {}", planned.change_id);
            }
        }
        return Ok(());
    }

    let outcome = prepared
        .commit(output)
        .context("Failed to render artifacts")?;
    warn_bom_coverage(outcome.bom_coverage);

    append_artifacts_audit(
        &ws,
        &outcome,
        format!(
            "Rendered {} artifact files to {}; no physical or topology state changed",
            outcome.paths.len(),
            output.display()
        ),
    )?;

    println!(
        "\nArtifact rendering complete in {:.2}s — {} files written:",
        start.elapsed().as_secs_f64(),
        outcome.paths.len()
    );
    for p in &outcome.paths {
        println!("  {}", p.display());
    }
    println!("Artifact set manifest digest: {}", outcome.manifest_digest);
    print_work_orders_not_written(&outcome);
    println!("No physical or topology state was changed.");

    Ok(())
}

/// Record one artifact-only audit row for a written set (RT-ARCH-767): the
/// families the set wrote plus `artifact_set_manifest`, the manifest and bound
/// plan digests, and why requested work orders were not written.
fn append_artifacts_audit(
    ws: &Workspace,
    outcome: &fabric_artifacts::ArtifactSetOutcome,
    details: String,
) -> Result<()> {
    let mut formats: Vec<String> = outcome.formats.iter().map(|f| f.to_string()).collect();
    formats.push("artifact_set_manifest".to_string());
    let details = match outcome.work_orders_not_written {
        Some(reason) => format!("{details}; work orders not written: {reason}"),
        None => details,
    };
    ws.append_audit(fabric_workspace::AuditEntry::now(
        fabric_workspace::AuditAction::ArtifactsGenerated {
            formats,
            manifest_digest: outcome.manifest_digest.clone(),
            plan_digest: outcome.plan_digest.clone(),
        },
        details,
    ))
}

fn print_work_orders_not_written(outcome: &fabric_artifacts::ArtifactSetOutcome) {
    if let Some(reason) = outcome.work_orders_not_written {
        println!("Work orders not written: {reason}.");
    }
}

/// Load a price list from exactly the bytes whose digest the artifact set
/// binds.
fn load_bound_price_list(
    parts_path: &Path,
) -> Result<(fabric_workspace::price_list::PriceList, String, String)> {
    let (price_list, digest) =
        fabric_workspace::price_list::PriceList::load_with_digest(parts_path)
            .context("Failed to load parts JSON/CSV")?;
    let media_type = if parts_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
    {
        "text/csv"
    } else {
        "application/json"
    };
    Ok((price_list, digest, media_type.to_string()))
}

/// One artifact export (RT-ARCH-771): what `artifacts`, `render-artifacts`
/// and `costed-bom` ask of the desired state. All three render through
/// [`prepare_export`], so a dry-run and a run cannot disagree.
struct ArtifactExport<'a> {
    command: &'static str,
    options: &'a ArtifactOptions,
    /// `artifacts --manufacturing`.
    manufacturing: bool,
    anchor_source: Option<&'a PathBuf>,
    plan: Option<&'a fabric_reconcile::receipt::ValidatedReconcilePlan>,
    classification: Option<&'a fabric_artifacts::PlannedChangeClassification>,
    pricing: Option<fabric_artifacts::PricingInput<'a>>,
    caller_files: Vec<fabric_artifacts::CallerArtifactFile>,
    /// Where the staging directory of a streamed set is made: beside the output, on its disk.
    stage_parent: &'a Path,
}

/// The directory a set bound for `output` stages its files in: the output's parent.
fn stage_parent_of(output: &Path) -> &Path {
    output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Render an export in memory: trusted root, materialization, validation,
/// supplement selection, then [`fabric_artifacts::prepare_artifact_set`].
///
/// The model-backed manufacturing supplement is used for `--manufacturing`,
/// or for mapped binary cables when anything other than the BOM is
/// requested, because the plain cable schedule cannot carry a position map.
/// It supports only the cable schedule and BOM bundle; any other family
/// requested on mapped binary cables is refused up front, naming the
/// families and the supported commands. A BOM-only or priced-BOM export uses
/// the plain path.
fn prepare_export(
    desired: &fabric_workspace::DesiredState,
    export: ArtifactExport<'_>,
) -> Result<fabric_artifacts::PreparedArtifactSet> {
    let options = export.options;
    let beyond_bom =
        options.cable_schedule || options.labels || options.face_sheets || options.work_orders;
    if let Some(term) = desired.term_model() {
        // A sealed term model is read as its terms, never as a flat fabric (RT-ARCH-1030): every
        // file streams from the stored model into the staging directory of the set.
        let model = &term.facts().model;
        let mapped = model.rows.iter().any(|(key, value)| {
            key.table == fabric_model::normalized::Table::CableTypes
                && !value["binary_map"].is_null()
        });
        if export.manufacturing || (mapped && beyond_bom) {
            if mapped {
                let mut unsupported = Vec::new();
                if !options.cable_schedule {
                    unsupported.push("a BOM without the cable schedule");
                }
                if !options.bom {
                    unsupported.push("a cable schedule without the BOM");
                }
                if options.labels {
                    unsupported.push("labels");
                }
                if options.face_sheets {
                    unsupported.push("face sheets");
                }
                if options.work_orders {
                    unsupported.push("work orders");
                }
                if export.pricing.is_some() {
                    unsupported.push("a priced BOM with the cable schedule");
                }
                anyhow::ensure!(
                    unsupported.is_empty(),
                    "{}: this design has mapped binary cables, which only the manufacturing cable \
                     schedule and BOM bundle can export; {} cannot be exported for it. Run `{} \
                     artifacts --cable-schedule --bom` for the bundle, or `{} costed-bom` for a \
                     priced BOM",
                    export.command,
                    unsupported.join(", "),
                    shell_executable(),
                    shell_executable(),
                );
            }
            // RT-ARCH-1041: the bundle is the sealed term model and its projections.
            anyhow::ensure!(
                options.cable_schedule
                    && options.bom
                    && !options.labels
                    && !options.face_sheets
                    && !options.work_orders
                    && export.plan.is_none()
                    && export.classification.is_none()
                    && export.pricing.is_none(),
                "manufacturing roundtrip requires cable schedule and BOM only; pricing, labels, \
                 face sheets and work orders are unsupported in this mode"
            );
            return crate::native_manufacturing::prepare_term_manufacturing_set(
                term,
                export.anchor_source,
                &export.caller_files,
                export.stage_parent,
            );
        }
        if let Some(source) = export.anchor_source {
            crate::native_manufacturing::admit_term_anchor_of(term, source)?;
        }
        return crate::term_artifacts::prepare_term_artifact_set(
            term,
            options,
            export.plan,
            export.classification,
            export.pricing.as_ref(),
            &export.caller_files,
            export.stage_parent,
        );
    }
    unreachable!("every workspace desired state is a sealed term model")
}

/// Materialize and validate the workspace's desired state for egress.
#[cfg(test)]
pub(crate) fn validated_workspace_view(
    fabric: &fabric_model::FabricDef,
    command: &str,
) -> Result<fabric_artifacts::ValidatedMaterializedView> {
    let trusted_fabric = trusted_fabric_for_workspace_artifacts(fabric)?;
    let materialized = fabric_engine::materialization::materialize(fabric, Default::default())
        .with_context(|| format!("Failed to materialize desired state for {command}"))?;
    fabric_trust::validate_materialized_view(
        &trusted_fabric,
        fabric_model::Unverified::new(
            materialized,
            fabric_model::Provenance::with_source(command, "materialized desired"),
        ),
    )
    .with_context(|| format!("Failed to validate materialized view for {command}"))
}

/// The inputs a set rendered now from `workspace` would bind (RT-ARCH-767):
/// the materialized view receipt digest, and the approved plan and
/// HEAD-desired change classification digests.
///
/// Only a latest plan that fails with a `PlanBindingError` (unapproved, stale
/// against the current desired state or observation, another tool version)
/// counts as "no current approved plan"; corrupt or unreadable workspace
/// state is an error, as it is for `render-artifacts` (RT-ARCH-035).
fn current_artifact_inputs(
    workspace: &Path,
) -> Result<(String, fabric_artifacts::WorkOrderInputs)> {
    let ws = Workspace::open(workspace)?;
    let desired = ws.load_desired()?;
    let fabric_workspace::DesiredState::TermModel(term) = &desired;
    let upstream = crate::term_artifacts::term_upstream(term)?.digest()?;
    let plan = match ws.load_latest_plan()? {
        None => None,
        Some(_) => match ws.load_operational_plan() {
            Ok(plan) => plan,
            Err(error)
                if error
                    .chain()
                    .any(|cause| cause.is::<fabric_reconcile::receipt::PlanBindingError>()) =>
            {
                eprintln!(
                    "note: workspace {} has no current approved plan: {error:#}",
                    workspace.display()
                );
                None
            }
            Err(error) => return Err(error),
        },
    };
    let work = match &plan {
        Some(plan) => fabric_artifacts::WorkOrderInputs {
            plan_digest: Some(fabric_artifacts::reconcile_plan_digest(plan)?),
            drift_classification_digest: change_aware_drift_classification(&ws, plan.plan())?
                .map(|planned| fabric_artifacts::drift_classification_digest(&planned))
                .transpose()?,
        },
        None => fabric_artifacts::WorkOrderInputs::default(),
    };
    Ok((upstream, work))
}

/// Verify an artifact set before operational use. With a workspace, the set
/// must also be bound to the workspace's current inputs (RT-ARCH-767).
pub(crate) fn cmd_verify_artifacts(
    dir: &Path,
    price_list: Option<&PathBuf>,
    workspace: Option<&PathBuf>,
) -> Result<()> {
    let pricing_catalog_digest = match price_list {
        Some(path) => Some(fabric_workspace::price_list::sha256_file_digest(path)?),
        None => None,
    };
    let (upstream_receipt_digest, work_order_inputs) = match workspace {
        Some(ws) => {
            let (upstream, work) = current_artifact_inputs(ws).with_context(|| {
                format!(
                    "Failed to read the current inputs of workspace {}",
                    ws.display()
                )
            })?;
            (Some(upstream), Some(work))
        }
        None => (None, None),
    };
    let verified = fabric_artifacts::verify_artifact_set(
        dir,
        &fabric_artifacts::ArtifactSetExpectations {
            upstream_receipt_digest,
            work_order_inputs,
            pricing_catalog_digest,
        },
    )
    .map_err(|error| {
        let stale_set = error.downcast_ref::<fabric_artifacts::StaleArtifactSet>();
        let stale = stale_set.is_some();
        // RT-ARCH-767 review: when only the price list changed, re-rendering
        // the workspace is not the fix; name the price list.
        let only_pricing = stale_set.is_some_and(|set| {
            !set.stale.is_empty()
                && set
                    .stale
                    .iter()
                    .all(|input| input.input == "pricing_catalog")
        });
        if let (true, Some(path)) = (only_pricing, price_list) {
            return error.context(format!(
                "Artifact set {} is stale for price list {}: it was priced with a \
                 different one; render the costed BOM again with --price-list {}",
                dir.display(),
                path.display(),
                path.display()
            ));
        }
        match (stale, workspace) {
            (true, Some(ws)) => error.context(format!(
                "Artifact set {} is stale for workspace {}; render it again",
                dir.display(),
                ws.display()
            )),
            (true, None) => error.context(format!("Artifact set {} is stale", dir.display())),
            (false, _) => error.context(format!(
                "Artifact set {} failed integrity verification",
                dir.display()
            )),
        }
    })?;
    println!(
        "Artifact set verified: {} files, manifest {}, producer fabric-artifacts {}",
        verified.entries.len(),
        verified.manifest_digest,
        verified.producer_version
    );
    for entry in &verified.entries {
        println!(
            "  {} [{}] {} ({} bytes)",
            entry.relative_path, entry.schema_kind, entry.digest, entry.size_bytes
        );
    }
    match workspace {
        Some(ws) => println!(
            "Bound inputs match the current state of workspace {}",
            ws.display()
        ),
        None => println!(
            "Input bindings were not compared with a workspace; pass --workspace <ws> to reject a set that is stale for it."
        ),
    }
    Ok(())
}

pub(crate) fn cmd_costed_bom(
    workspace_path: &PathBuf,
    parts_path: &PathBuf,
    output: &PathBuf,
    authority_policy: AuthorityPolicy,
) -> Result<()> {
    let authority = construction_egress_authority(authority_policy, "costed-bom")?;
    info!("Generating costed BOM from {:?}", workspace_path);
    let start = Instant::now();

    let ws = Workspace::open(workspace_path).context("Failed to open workspace")?;
    let desired = ws.load_desired()?;
    let (price_list, catalog_digest, catalog_media_type) = load_bound_price_list(parts_path)?;

    let resolve = |item: &fabric_artifacts::BomLine| resolve_workspace_price(&price_list, item);
    let no_options = ArtifactOptions {
        cable_schedule: false,
        bom: false,
        labels: false,
        face_sheets: false,
        work_orders: false,
    };
    let outcome = prepare_export(
        &desired,
        ArtifactExport {
            command: "costed-bom",
            options: &no_options,
            manufacturing: false,
            anchor_source: None,
            plan: None,
            classification: None,
            pricing: Some(fabric_artifacts::PricingInput {
                resolve: &resolve,
                catalog_digest,
                catalog_media_type,
            }),
            caller_files: vec![egress_authority_metadata_file(authority)?],
            stage_parent: stage_parent_of(output),
        },
    )?
    .commit(output)?;
    let mut costed = outcome
        .costed
        .clone()
        .context("costed artifact set did not render costed_bom.csv")?;
    costed.path = outcome.manifest_path.with_file_name("costed_bom.csv");
    let authority_path = outcome.manifest_path.with_file_name("authority.json");
    append_artifacts_audit(
        &ws,
        &outcome,
        format!(
            "Generated costed BOM artifact set with {} files",
            outcome.paths.len()
        ),
    )?;

    println!(
        "Costed BOM generated in {:.2}s: {}",
        start.elapsed().as_secs_f64(),
        costed.path.display()
    );
    println!(
        "  {} line items, {} parts in reference",
        costed.line_count,
        price_list.len()
    );
    println!("  Authority metadata: {}", authority_path.display());
    println!(
        "  Artifact set manifest: {} ({})",
        outcome.manifest_path.display(),
        outcome.manifest_digest
    );
    // RT-ARCH-757: a total over a partially priced BOM is a priced subtotal.
    for (currency, total) in &costed.totals {
        if costed.unpriced_count == 0 {
            println!("  Grand total: {} {}", total, currency);
        } else {
            println!(
                "  Priced subtotal: {} {} ({} of {} lines unpriced)",
                total, currency, costed.unpriced_count, costed.line_count
            );
        }
    }
    warn_costed_bom_completeness(&costed);

    Ok(())
}

/// RT-ARCH-757: warn when the validated BOM lists component lines without a
/// part.
fn warn_bom_coverage(coverage: Option<fabric_artifacts::BomCoverage>) {
    if let Some(coverage) = coverage.filter(|coverage| coverage.unbound_lines > 0) {
        eprintln!(
            "WARNING: {} of {} component lines in validated_materialized_bom.csv \
             have no bound part (part_status=unbound). A part binds when the component's \
             specification declares a \"part_number\" field (an opaque string, set in the specifications \
             file design.json names; see specifications/README.md, Configured product \
             profiles); --parts FILE then prices the bound lines",
            coverage.unbound_lines, coverage.component_lines
        );
    }
}

/// Stderr warnings shared by every command that writes a costed BOM.
fn warn_costed_bom_completeness(costed: &fabric_artifacts::CostedBomSummary) {
    if costed.totals.len() > 1 {
        eprintln!("WARNING: totals span multiple currencies; no conversion applied");
    }
    if costed.unpriced_count > 0 {
        eprintln!(
            "WARNING: {} of {} BOM lines are unpriced and excluded from totals; \
             costed_bom.csv marks them price_status=unpriced and has no grand total",
            costed.unpriced_count, costed.line_count
        );
    }
}

pub(crate) fn cmd_artifacts(
    workspace_path: &PathBuf,
    output: &PathBuf,
    cable_schedule: bool,
    bom: bool,
    labels: bool,
    face_sheets: bool,
    work_orders: bool,
    all: bool,
    manufacturing: bool,
    parts_path: Option<&PathBuf>,
    anchor_source: Option<&PathBuf>,
    authority_policy: AuthorityPolicy,
) -> Result<()> {
    let authority = construction_egress_authority(authority_policy, "artifacts")?;
    info!("Generating artifacts from {:?}", workspace_path);
    let start = Instant::now();

    let ws = Workspace::open(workspace_path).with_context(|| {
        format!(
            "Failed to open workspace {}. Create one with: {} design path/to/design.v --workspace {}",
            workspace_path.display(),
            shell_executable(),
            shell_path(workspace_path),
        )
    })?;

    let desired = ws.load_desired().context(
        "No desired state found. Run 'computwin design <input> --workspace <workspace>' first.",
    )?;

    // The ordinary review path needs no reconciliation plan. Keep work orders
    // and other exports opt-in, either individually or through --all.
    let default_review = !cable_schedule && !bom && !labels && !face_sheets && !work_orders;
    let options = if all {
        ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: true,
            face_sheets: true,
            work_orders: true,
        }
    } else {
        ArtifactOptions {
            cable_schedule: cable_schedule || default_review,
            bom: bom || default_review,
            labels,
            face_sheets,
            work_orders,
        }
    };

    // RT-ARCH-771: --parts prices the BOM; refuse it, before anything is
    // read for writing, when no BOM is exported rather than ignore it.
    anyhow::ensure!(
        parts_path.is_none() || options.bom,
        "--parts prices the BOM, which this export does not include; add --bom or --all, or drop --parts"
    );

    // Load plan for work orders if requested
    let validated = if options.work_orders {
        ws.load_operational_plan()
            .context("Failed to load latest reconciliation plan")?
    } else {
        None
    };
    let plan = validated.as_ref().map(|validated| validated.plan());
    let drift_classification = match plan {
        Some(plan) => change_aware_drift_classification(&ws, plan)?,
        None => None,
    };

    let bound_prices = match parts_path {
        Some(parts_path) => Some(load_bound_price_list(parts_path)?),
        None => None,
    };
    let resolve = |item: &fabric_artifacts::BomLine| match &bound_prices {
        Some((price_list, _, _)) => resolve_workspace_price(price_list, item),
        None => anyhow::bail!("no price list was supplied"),
    };
    let pricing =
        bound_prices
            .as_ref()
            .map(|(_, digest, media_type)| fabric_artifacts::PricingInput {
                resolve: &resolve,
                catalog_digest: digest.clone(),
                catalog_media_type: media_type.clone(),
            });
    let outcome = prepare_export(
        &desired,
        ArtifactExport {
            command: "artifacts",
            options: &options,
            manufacturing,
            anchor_source,
            plan: validated.as_ref(),
            classification: drift_classification.as_ref(),
            pricing,
            caller_files: vec![egress_authority_metadata_file(authority)?],
            stage_parent: stage_parent_of(output),
        },
    )
    .and_then(|prepared| prepared.commit(output))
    .context("Failed to generate artifacts")?;
    if let Some(costed) = &outcome.costed {
        warn_costed_bom_completeness(costed);
    }
    warn_bom_coverage(outcome.bom_coverage);
    let paths = outcome.paths.clone();

    append_artifacts_audit(
        &ws,
        &outcome,
        format!("Generated {} artifact files", paths.len()),
    )?;

    println!(
        "Generated {} artifact files in {:.2}s:",
        paths.len(),
        start.elapsed().as_secs_f64()
    );
    for p in &paths {
        println!("  {}", p.display());
    }
    println!("Artifact set manifest digest: {}", outcome.manifest_digest);
    print_work_orders_not_written(&outcome);
    println!("Scope: diagnostic engineering review.");

    Ok(())
}

/// Quote paths in copyable POSIX-shell command suggestions. User paths may
/// contain spaces, apostrophes or shell metacharacters.
pub(super) fn shell_path(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\"'\"'"))
}

pub(super) fn shell_executable() -> String {
    // Bundled launchers preserve their own path because invoking the core
    // binary directly would omit the bundle's runtime/library environment.
    let executable = std::env::var_os("COMPUTWIN_EXECUTABLE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("computwin"));
    shell_path(&executable)
}

/// Import a verified, complete native-model-backed review bundle without HDL execution.
pub(crate) fn cmd_import_manufacturing(
    input: &Path,
    workspace: &Path,
    anchor_source: Option<&PathBuf>,
    policy: AuthorityPolicy,
) -> Result<()> {
    let authority = construction_egress_authority(policy, "import-manufacturing")?;
    anyhow::ensure!(
        !workspace.exists(),
        "manufacturing import requires a new workspace; existing state is not replaced"
    );
    let imported = crate::native_manufacturing::import_bundle(input, anchor_source)
        .context("Failed to verify model-backed manufacturing bundle")?;
    let state = fabric_workspace::DesiredState::TermModel(fabric_workspace::TermModel::read(
        &imported.model_file,
        &imported.seal,
        "import-manufacturing",
    )?);
    save_workspace_revision(
        workspace,
        &state.name(),
        &state,
        "import verified native manufacturing bundle",
        None,
        authority,
    )?;
    println!(
        "Imported model-backed manufacturing review workspace: {}",
        workspace.display()
    );
    println!("CSV/BOM rows were checked against the captured native model. Edit HDL/specifications and regenerate to change the design.");
    println!("Scope: diagnostic engineering review.");
    Ok(())
}

#[cfg(test)]
pub(crate) fn trusted_fabric_for_workspace_artifacts<'fabric>(
    fabric: &'fabric fabric_model::FabricDef,
) -> Result<fabric_trust::Validated<&'fabric fabric_model::FabricDef>> {
    fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::WorkspaceSnapshot,
        &trust_connector_catalog(fabric)?,
        fabric_model::Unverified::new(
            fabric,
            fabric_model::Provenance::with_source("computwin artifacts", "workspace desired"),
        ),
    )
    .context("Workspace FabricDef root validation failed")
}

fn resolve_workspace_price(
    price_list: &fabric_workspace::price_list::PriceList,
    item: &fabric_artifacts::BomLine,
) -> anyhow::Result<fabric_artifacts::ResolvedCost> {
    let resolved = price_list.resolve(item.part.as_ref())?;
    Ok(fabric_artifacts::ResolvedCost {
        part_key: resolved.part_key,
        part_number: resolved.part_number,
        unit_price: resolved.unit_price,
        currency: resolved.currency,
    })
}

#[cfg(test)]
fn exact_regex_pattern(identity: &str) -> String {
    let mut pattern = String::from("regex:^");
    for character in identity.chars() {
        if matches!(
            character,
            '.' | '^' | '$' | '|' | '?' | '*' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '\\'
        ) {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('$');
    pattern
}

#[cfg(test)]
pub(super) fn exact_device_rules_from_fabric(
    fabric: &fabric_model::FabricDef,
) -> Vec<fabric_model::DeviceRule> {
    let switch_rules = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
        .map(|device| fabric_model::DeviceRule {
            pattern: exact_regex_pattern(&device.path),
            role: fabric_model::DeviceRuleRole::Switch {
                tier: device.tier.clone(),
            },
            rack: "exact-workspace-owner".into(),
            row: "exact-workspace-owner".into(),
        });
    let compute_rules = fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| group.computes.iter()))
        .map(|device| fabric_model::DeviceRule {
            pattern: exact_regex_pattern(&device.path),
            role: fabric_model::DeviceRuleRole::Compute,
            rack: "exact-workspace-owner".into(),
            row: "exact-workspace-owner".into(),
        });
    switch_rules.chain(compute_rules).collect()
}

#[cfg(test)]
mod exact_device_rule_tests {
    use super::exact_device_rules_from_fabric;
    use fabric_model::{
        parse_cutsheet, CableMedium, CutSheetOptions, FabricDef, PortDef, PortDirection, SwitchDef,
    };

    /// RT-ARCH-763: a switch whose authored tier is named "compute" stays a
    /// switch; the rule's typed role, not the tier string, decides the class.
    #[test]
    fn exact_rules_keep_compute_tier_switches_as_switches() {
        let mut fabric = FabricDef::new("compute-tier-routers");
        for (index, name) in ["r0", "r1"].into_iter().enumerate() {
            fabric.switches.push(SwitchDef {
                name: name.into(),
                path: name.into(),
                tier: "compute".into(),
                num_ports: 1,
                ports: vec![PortDef {
                    index: index as u32,
                    path: format!("{name}/p{index}"),
                    direction: PortDirection::Fabric,
                }],
                ..Default::default()
            });
        }
        let csv =
            "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\n\
                   C1,r0,r0/p0,r1,r1/p1,LcDuplex,LcDuplex,2,1.0\n";
        let options = CutSheetOptions {
            device_rules: exact_device_rules_from_fabric(&fabric),
            medium: Some(CableMedium::Fiber),
            ..Default::default()
        };
        let result = parse_cutsheet(csv.as_bytes(), &options).unwrap();
        let mut switches: Vec<(&str, &str)> = result
            .fabric
            .switches
            .iter()
            .map(|switch| (switch.name.as_str(), switch.tier.as_str()))
            .collect();
        switches.sort_unstable();
        assert_eq!(switches, [("r0", "compute"), ("r1", "compute")]);
        assert!(result.fabric.computes.is_empty());
    }
}
