use super::*;

/// A command's input identifies a term model by its explicit SQLite name or by a directory
/// advertising that model. Return the directory even when the model pair is incomplete.
pub(crate) fn term_model_input_dir(input: &Path) -> Result<Option<&Path>> {
    if let Some(dir) = crate::term_graph::explicit_term_model_dir(input) {
        return Ok(Some(dir));
    }
    Ok((input.is_dir() && is_sealed_term_model(input)?).then_some(input))
}

/// The term pair or its declared format selects term admission, even if a
/// file has been removed.
pub(super) fn is_sealed_term_model(dir: &Path) -> Result<bool> {
    Ok(dir.join(crate::term_graph::MODEL_FILE).try_exists()?
        || dir.join(crate::term_graph::SEAL_FILE).try_exists()?
        || declared_system_model_format(dir)?.is_some_and(|fmt| fmt.is_normalized_sqlite()))
}

/// The authority claims of a sealed term model directory: integrity alone never establishes
/// authority. A `checked` claim is honored only after the term certificate
/// (`trust/native-design.json`) re-derives from the rows of the sealed model
/// (RT-ARCH-1042); any other claim above diagnostic is refused. Returns the evidence level the
/// directory has earned: `Checked` after the certificate re-derived, else `DiagnosticOnly`.
pub(super) fn authority_for_seal(
    dir: &Path,
    seal: &fabric_engine::model_store::Seal,
) -> Result<EvidenceLevel> {
    if !claims_checked(dir, seal)? {
        return Ok(EvidenceLevel::DiagnosticOnly);
    }
    let certificate = read_certificate(dir)?;
    let model =
        fabric_engine::model_store::read_sealed(&dir.join(crate::term_graph::MODEL_FILE), seal)?;
    admit_certificate(dir, seal, &certificate, &model, None)?;
    Ok(EvidenceLevel::Checked)
}

#[cfg(test)]
pub(super) fn check_term_model_authority(dir: &Path) -> Result<EvidenceLevel> {
    let bytes = std::fs::read(dir.join(crate::term_graph::SEAL_FILE))?;
    authority_for_seal(dir, &fabric_engine::model_store::Seal::from_json(&bytes)?)
}

pub(crate) fn claims_checked(
    input: &Path,
    seal: &fabric_engine::model_store::Seal,
) -> Result<bool> {
    let standalone = crate::term_graph::explicit_term_model_dir(input);
    let dir = standalone.unwrap_or(input);
    let metadata_path = dir.join(GRAPH_AUTHORITY_METADATA_PATH);
    if !metadata_path.try_exists()? {
        return Ok(false);
    }
    let metadata: PersistedAuthorityMetadata =
        serde_json::from_slice(&std::fs::read(metadata_path)?)
            .context("malformed native graph authority metadata")?;
    let outcome = metadata.into_outcome()?;
    // A directly inspected database supplies its own diagnostic identity.
    // A checked claim always binds the authority marker to the model format.
    anyhow::ensure!(
        metadata.system_model_format == Some(seal.model_format)
            || (standalone.is_some() && outcome.evidence_level == EvidenceLevel::DiagnosticOnly),
        "authority metadata does not describe a sealed term model"
    );
    if outcome.evidence_level == EvidenceLevel::DiagnosticOnly {
        return Ok(false);
    }
    anyhow::ensure!(
        outcome.evidence_level == EvidenceLevel::Checked,
        "native system model integrity cannot establish claimed graph authority"
    );
    Ok(true)
}

pub(crate) fn read_certificate(
    directory: &Path,
) -> Result<fabric_trust::native_certificate::NativeDesignCertificate> {
    fabric_trust::native_certificate::read_native_certificate(directory)
        .map_err(|error| anyhow::anyhow!("{error}"))
        .context(
            "graph metadata claims checked evidence but the native certificate did not re-derive",
        )
}

/// Verify the claim against the same authenticated rows used by the requesting command.
pub(crate) fn admit_certificate(
    dir: &Path,
    seal: &fabric_engine::model_store::Seal,
    certificate: &fabric_trust::native_certificate::NativeDesignCertificate,
    stored: &fabric_engine::model_store::StoredModel,
    rebuilt: Option<&fabric_engine::model_store::StoredModel>,
) -> Result<()> {
    crate::term_certificate::check(certificate, stored, &seal.model_id, rebuilt).context(
        "graph metadata claims checked evidence but the native certificate did not re-derive",
    )?;
    if seal.graph.is_none() {
        check_published_elaboration_evidence(dir, &stored)?;
    }
    Ok(())
}

/// Check the optional evidence emitted beside a normalized checked model. Older graph-backed
/// archives bind the sidecar inside their existing graph artifact digest.
fn check_published_elaboration_evidence(
    dir: &Path,
    stored: &fabric_engine::model_store::StoredModel,
) -> Result<()> {
    let actual = match std::fs::read(dir.join(MODEL_OUTPUT_EVIDENCE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("cannot read elaboration-evidence.json"),
    };
    let fact = fabric_engine::term_graph::producer_fact(stored, "evidence")
        .context("cannot recover elaboration-evidence.json from the authenticated model")?
        .context("the authenticated model does not retain elaboration-evidence.json inputs")?;
    let evidence: fabric_verilog::elaborate::Evidence =
        serde_json::from_value(fact).context("invalid authenticated elaboration evidence")?;
    anyhow::ensure!(
        actual == serde_json::to_vec_pretty(&evidence)?,
        "elaboration-evidence.json differs from the authenticated elaboration evidence"
    );
    Ok(())
}

/// The reader of sealed term models the workspace uses (`main` registers it): the file is verified
/// against its seal (file digest, every term and section digest, model id), and its stored terms
/// are read once. There is no flat view and no bound (RT-ARCH-1036).
pub(crate) fn read_term_model(
    path: &Path,
    seal: &[u8],
    _reader: &str,
) -> Result<fabric_workspace::TermRead> {
    let seal = fabric_engine::model_store::Seal::from_json(seal)?;
    let stored = std::sync::Arc::new(fabric_engine::model_store::read_sealed(path, &seal)?);
    let (ranges, points) = crate::term_resolver::route_readers(stored.clone());
    Ok(fabric_workspace::TermRead {
        ranges,
        points,
        model: fabric_workspace::SharedTermModel::new(stored.clone()),
        checks: stored.checks.clone(),
        seal: seal.to_json()?,
        sha256: seal.sha256,
    })
}

/// Load the desired state of a sealed term model file or directory. Verify the file against its
/// seal and admit the report rows stored by the build.
pub(super) fn load_term_workspace_state(
    command: &str,
    input: &Path,
    full_report: bool,
) -> Result<fabric_workspace::DesiredState> {
    let dir = crate::term_graph::explicit_term_model_dir(input).unwrap_or(input);
    let model_path = dir.join(MODEL_OUTPUT_FILES[0]);
    let seal = std::fs::read(dir.join(MODEL_OUTPUT_FILES[1]))
        .context("the model has no integrity seal (trust/model.sqlite.json)")?;
    // New workspace revisions store only the normalized pair. The generic
    // reader still retains the original seal when replaying existing history.
    let admitted = fabric_engine::model_store::Seal::from_json(&seal)?;
    authority_for_seal(dir, &admitted)?;
    let seal = crate::term_graph::detached_publication_seal(&admitted, seal)?;
    let model = fabric_workspace::TermModel::read(&model_path, &seal, command)?;
    // The stored rows are inside the file digest the reader verified.
    let rows = model
        .facts()
        .checks
        .iter()
        .map(fabric_validate::CheckResult::from_stored_row)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("the stored report rows are malformed")?;
    let report = fabric_validate::ValidationReport::from_checks(rows, 0);
    admit_design_report(&report, input, full_report)?;
    Ok(fabric_workspace::DesiredState::TermModel(model))
}

/// Print what a design's checks say, as `design` does, and refuse a failed report.
pub(super) fn admit_design_report(
    report: &fabric_validate::ValidationReport,
    input: &Path,
    full_report: bool,
) -> Result<()> {
    if !report.passed() || (report.summary().failed_warnings > 0 && full_report) {
        print_text_report(report);
    } else if report.summary().failed_warnings > 0 {
        let summary = report.summary();
        println!(
            "Validation: PASS ({} passed, {} info, {} warnings); `{} validate {}` or `design --report` prints every row.",
            summary.passed,
            summary.failed_informational,
            summary.failed_warnings,
            shell_executable(),
            shell_path(input),
        );
    }
    anyhow::ensure!(
        report.passed(),
        "native workspace model failed validation: {}",
        summarize_failed_report(report)
    );
    Ok(())
}

/// Steps V1 to V6 of `computwin validate <dir>` on a sealed term model (RT-ARCH-814 step 7v):
/// open, seal, verification of every digest, the authority claims, the optional re-derivation
/// from the sources, then verification of the stored report rows. When the validator can rederive
/// only part of the stored report, it includes a warning describing that coverage.
pub(super) fn validate_term_model(
    dir: &Path,
    sources: Option<&Path>,
    checks_filter: Option<&str>,
    denied_warning_check_names: &[String],
    format: ValidateFormat,
    authority_policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
) -> Result<()> {
    validate_term_dir(
        dir,
        sources,
        checks_filter,
        denied_warning_check_names,
        format,
        authority_policy,
        constraints,
        None,
    )
}

pub(super) fn graph_only_checks() -> [&'static str; 2] {
    [
        fabric_validate::graph::FabricOnlyNMinus1Resilience::DESCRIPTOR.name(),
        fabric_validate::graph::FabricOnlyNMinus1PerNicResilience::DESCRIPTOR.name(),
    ]
}

#[allow(clippy::too_many_arguments)]
pub(super) fn validate_term_dir(
    dir: &Path,
    sources: Option<&Path>,
    checks_filter: Option<&str>,
    denied_warning_check_names: &[String],
    format: ValidateFormat,
    authority_policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
    from_sources: Option<&Path>,
) -> Result<()> {
    let started = Instant::now();
    let model_path = dir.join(crate::term_graph::MODEL_FILE);
    // V1: the format and the schema.
    anyhow::ensure!(
        model_path.is_file(),
        "validate input has no sealed term model (model.sqlite)"
    );
    let filter_set = parse_check_filter(checks_filter);
    if let Some(names) = filter_set.as_deref() {
        validate_check_filter_names(names)?;
    }
    let requested_checks = graph_only_checks().map(|name| {
        filter_set
            .as_ref()
            .is_some_and(|selected| selected.iter().any(|s| s == name))
    });
    let projection_check = graph_only_checks()
        .into_iter()
        .zip(requested_checks)
        .find_map(|(name, requested)| requested.then_some(name));
    // V2: the seal.
    let seal_bytes = std::fs::read(dir.join("trust/model.sqlite.json"))
        .context("validate input has no model integrity seal (trust/model.sqlite.json)")?;
    let seal = fabric_engine::model_store::Seal::from_json(&seal_bytes)?;
    // V2 and V3: the file digest, every term digest, every section digest and the model id.
    let sealed_source = from_sources.is_some();
    let verify_saved = !sealed_source && sources.is_none();
    let graph;
    let verify_companion = || -> Result<_> {
        fabric_model::stage_timing::mark("validate_verify_model");
        let companion = crate::term_graph::verify_graph_opened(dir, &seal)?;
        fabric_model::stage_timing::mark("validate_verify_graph");
        Ok(companion)
    };
    let checked = claims_checked(dir, &seal)?;
    let mut primary_opt_in = None;
    let mut verified_primary_report = false;
    let (
        model_id,
        mut evidence_level,
        stored_rows,
        optical,
        latency,
        has_stand_ins,
        has_omissions,
        admitted_report,
        persisted,
        authored_replay,
    ) = {
        use fabric_engine::model_store::physical;
        use fabric_model::normalized::Table;
        let db = physical::open_sealed(&model_path, &seal)?;
        graph = verify_companion()?;
        // Refuse an unsupported authority claim before deriving its cable routes.
        let certificate = checked.then(|| read_certificate(dir)).transpose()?;
        let authored_replay = Some(physical::replay_authored_clauses(&db)?);
        // An exact rebuild already evaluates the engineering report. Its original
        // archive needs projected wiring only for a graph check or a certificate.
        let requires_projection = (projection_check.is_some() && !verify_saved)
            || checked
            || authored_replay
                .as_ref()
                .is_some_and(|r| r.required_proof_clauses > 0);
        let mut try_primary_report = false;
        let mut stored = std::sync::Arc::new(physical::load_with_graph_if(&db, |primary| {
            try_primary_report = verify_saved
                && !requires_projection
                && graph.is_none()
                && primary.model.present.contains(&Table::DomainDecls)
                && primary.model.present.contains(&Table::TopoLogicalLinks)
                && !crate::survivability::requested(primary);
            requires_projection || (verify_saved && !try_primary_report)
        })?);
        let admit = |model| fabric_engine::model_store::SavedReportModel::from_physical(model);
        let mut admitted = verify_saved.then(|| admit(stored.clone())).transpose()?;
        if try_primary_report {
            if projection_check.is_some() {
                primary_opt_in = crate::term_validate::failure_checks::primary_budget_refusal(
                    stored.clone(),
                    requested_checks,
                )?;
            }
            if projection_check.is_none() || primary_opt_in.is_some() {
                let report = admitted.as_ref().context("missing saved physical report")?;
                verified_primary_report =
                    crate::term_certificate::verify_primary_saved_report(report)?;
            }
            if !verified_primary_report {
                // Within-budget checks and wider topologies replay the projected wiring.
                primary_opt_in = None;
                stored = std::sync::Arc::new(physical::load_for_graph(&db)?);
                admitted = Some(admit(stored.clone())?);
            }
        }
        let rebuilt_model = if let Some(source) = sources {
            let scratch = tempfile::tempdir()?;
            let rebuilt = crate::snapshot_compiler::rebuild_matching_saved(
                source,
                scratch.path(),
                constraints,
                &seal,
                &stored,
            )?;
            if checked {
                let rebuilt_db =
                    physical::open_sealed(&scratch.path().join("model.sqlite"), &rebuilt)?;
                Some(physical::load_for_graph(&rebuilt_db)?)
            } else {
                None
            }
        } else {
            None
        };
        let level = if let Some(certificate) = certificate {
            admit_certificate(dir, &seal, &certificate, &stored, rebuilt_model.as_ref())?;
            EvidenceLevel::Checked
        } else {
            EvidenceLevel::DiagnosticOnly
        };
        let has_rows = |table| stored.model.rows.keys().any(|key| key.table == table);
        (
            seal.model_id.clone(),
            level,
            stored.checks.clone(),
            stored.optical_budgets()?,
            stored.latency_bounds()?,
            has_rows(Table::ComponentStandIns),
            has_rows(Table::ComponentOmissions),
            admitted,
            Some(stored),
            authored_replay,
        )
    };
    if projection_check.is_some() {
        for row in &stored_rows {
            if let Some(name) = row["check_name"]
                .as_str()
                .filter(|name| graph_only_checks().contains(name))
            {
                anyhow::bail!("the stored report contains the opt-in finding {name}");
            }
        }
    }
    if !sealed_source {
        if let Some(stored) = persisted.as_deref() {
            crate::survivability::inspect(dir, stored, &seal)?;
        }
    }
    let archived_components = if let Some(companion) = &graph {
        let stored = persisted.as_ref().expect("archive model loaded");
        Some(
            crate::term_view::check_companion(companion, stored.clone())
                .context("native system model and persisted graph disagree")?
                .1,
        )
    } else {
        None
    };
    let complete = if verified_primary_report {
        true
    } else if let Some(admitted) = &admitted_report {
        if archived_components.is_some() {
            if let Some(report) = crate::term_certificate::rederive_saved_report(admitted)? {
                crate::term_validate::hold_stored_to_recomputed(
                    &admitted.stored().checks,
                    &report,
                )?;
                true
            } else {
                false
            }
        } else {
            crate::term_certificate::verify_admitted_saved_report(admitted)?
        }
    } else if verify_saved {
        crate::term_certificate::verify_saved_report(
            persisted
                .as_deref()
                .context("missing model for report verification")?,
        )?
    } else {
        // A fresh source validation already ran the complete producer checks.
        // Explicit source replay above also compares the full report before filtering.
        true
    };
    // When a structural summary cannot decide a checked request, evaluate the
    // topology rows against physical adjacency and verify the remaining findings
    // independently. Preserve the diagnostic coverage report if facts are absent.
    let full_replay = authority_policy == AuthorityPolicy::RequireChecked
        || archived_components.is_some()
        || projection_check.is_some();
    let complete = if !complete && full_replay {
        let stored = persisted
            .as_ref()
            .context("missing model for report replay")?;
        if let Some(report) = crate::term_query_graph::wired_report(
            stored.clone(),
            admitted_report.as_ref(),
            archived_components.as_ref(),
        )? {
            crate::term_validate::hold_stored_to_recomputed(&stored.checks, &report)?;
            true
        } else {
            false
        }
    } else {
        complete
    };
    let native_opt_in = if primary_opt_in.is_some() {
        primary_opt_in
    } else if projection_check.is_some() {
        let stored = persisted.as_ref().expect("opt-in model loaded");
        let [aggregate, per_nic] = requested_checks;
        let run = |components: &fabric_analysis::StaticComponentIndex<'_>| {
            let checks =
                fabric_verify::design_validation::fabric_failure_checks(aggregate, per_nic);
            fabric_validate::run_graph_checks_prepared(&checks, components)
        };
        Some(if let Some(components) = &archived_components {
            run(components)
        } else if let Some(findings) =
            crate::term_validate::failure_checks::recompute(stored.clone(), requested_checks)?
        {
            findings
        } else {
            let (_files, topology) = crate::term_query_graph::open(stored.clone())?;
            run(&fabric_analysis::StaticComponentIndex::build(&topology)?)
        })
    } else {
        None
    };
    let pin_lines = if let Some(path) = from_sources.filter(|_| format == ValidateFormat::Text) {
        let project = fabric_verilog::project::Project::load(path)?;
        let model = persisted
            .as_deref()
            .context("missing source validation model")?;
        fabric_engine::verilog_pin_tables::lines_of_term_bindings(
            &project,
            &model.bindings.specifications,
        )?
    } else {
        Vec::new()
    };
    let (report, disclosures) = {
        let mut proved_power_budgets = None;
        let mut rows = stored_rows
            .iter()
            .map(fabric_validate::CheckResult::from_stored_row)
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("the stored report rows are malformed")?;
        if verify_saved {
            let saved = persisted
                .as_ref()
                .expect("model loaded for saved verification");
            if !complete {
                // A structural certificate may re-derive while the report contains
                // other producer rows that the saved reader cannot yet prove.
                evidence_level = EvidenceLevel::DiagnosticOnly;
                let mut checked = crate::term_validate::check_saved_reachability(saved)?;
                checked.extend(
                    crate::term_validate::bridges::check_saved_bridges_and_isolation(saved)?,
                );
                checked.extend(crate::term_validate::degree::check_saved_uniform_degree(
                    saved,
                )?);
                checked.extend(crate::term_validate::check_saved_downstream_power(saved)?);
                if let Some(budgets) = crate::term_validate::check_saved_power_budget_policy(saved)?
                {
                    if !budgets.is_empty() {
                        checked.push(
                            fabric_verify::producer_checks::POWER_BUDGET_NEAR_CAP_CHECK
                                .name()
                                .to_owned(),
                        );
                    }
                    if fabric_engine::build::power_membership::has_scoped_budgets(saved) {
                        proved_power_budgets = Some(budgets);
                    }
                }
                checked.extend(crate::term_validate::check_saved_power_terminals(saved)?);
                checked.extend(crate::term_validate::check_saved_mating(saved)?);
                checked.extend(crate::term_validate::cable_reach::check_saved_cable_reach(
                    saved,
                )?);
                checked.extend(crate::term_validate::placement::check_saved_placement(
                    saved,
                )?);
                let coverage = if checked.is_empty() {
                    "the checks of this model were decided when it was built and are not recomputed from the stored rows (step 10)".to_owned()
                } else {
                    format!(
                        "recomputed from the stored terms: {}; the other checks were decided when the model was built",
                        checked.join(", ")
                    )
                };
                rows.push(fabric_validate::CheckResult::from_stored_row(
                    &serde_json::json!({
                        "check_name": "validate.rederivation",
                        "severity": "warning",
                        "passed": false,
                        "message": format!(
                            "{coverage}; integrity verified, model id {model_id}"
                        ),
                        "stage": "structure",
                    }),
                )?);
            }
        }
        if let Some(opt_in) = native_opt_in {
            // These rows follow the five default GraphIR checks, before the
            // conductor/geometry/producer rows. They are never producer facts.
            let after_graph = rows
                .iter()
                .position(|row| row.check_name() == "graph.uniform_degree");
            let at = after_graph.map_or(0, |index| index + 1);
            rows.splice(at..at, opt_in);
        }
        let report = fabric_validate::ValidationReport::from_checks(
            rows,
            started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        );
        let report = apply_check_filter(report, filter_set.as_deref())?;
        // A complete saved proof also checks the producer disclosures it exposes.
        let mut disclosures = Disclosures {
            authored_replay,
            ..Default::default()
        };
        if let Some(persisted) = persisted {
            if sealed_source || complete || sources.is_some() {
                disclosures.producer = persisted.disclosures()?;
            } else if let Some(budgets) = proved_power_budgets {
                // The scope and watts were independently verified even if an
                // unrelated saved check could not be replayed.
                disclosures.producer.power_budgets = budgets;
            }
            if has_stand_ins || has_omissions {
                disclosures.read_components(persisted, format)?;
            }
        }
        (report, disclosures)
    };
    show_validation(
        &report,
        disclosures,
        &optical,
        latency.as_ref(),
        pin_lines,
        format,
        AuthorityOutcome::new(authority_policy, evidence_level),
        denied_warning_check_names,
        sealed_source,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_validation(
    report: &fabric_validate::ValidationReport,
    mut disclosures: Disclosures,
    optical: &fabric_model::optical::OpticalBudgets,
    latency: Option<&fabric_model::latency::LatencyBounds>,
    pin_lines: Vec<String>,
    format: ValidateFormat,
    authority: AuthorityOutcome,
    denied_warning_check_names: &[String],
    source: bool,
) -> Result<()> {
    disclosures.optical_findings = optical.findings().cloned().collect();
    if let Some(latency) = latency {
        disclosures.latency_findings = latency.findings().cloned().collect();
    }
    // A report in any format rejects the same invalid omission totals.
    fabric_model::omissions::summarize(&disclosures.omissions).map_err(anyhow::Error::msg)?;
    let denial = evaluate_warning_denial(report, denied_warning_check_names)?;
    let verdict = Verdict::new(
        report,
        authority,
        (!denied_warning_check_names.is_empty()).then_some(&denial),
    );
    if format == ValidateFormat::ValidationReportV1 {
        print_validation_report(report, authority, verdict.warning_denial)?;
    } else if format == ValidateFormat::Json {
        print_validation_json(report, authority, verdict.warning_denial, &disclosures)?;
    } else {
        print_text_report_details(report);
        print_disclosures(&disclosures)?;
        print_optical_warnings(optical);
        if let Some(latency) = latency {
            print_latency_warnings(latency);
        }
        for line in pin_lines {
            println!("{line}");
        }
        print_authority_line(&verdict);
        print_verdict(report, &verdict);
    }
    if source {
        return verdict.require(
            report,
            "Verilog system model failed native validation",
            "Verilog validation",
            "Verilog validation",
        );
    }
    verdict.require(
        report,
        "persisted graph failed validation",
        "persisted graph validation",
        "graph validation",
    )
}
