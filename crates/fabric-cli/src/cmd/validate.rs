use super::*;

/// Under `--constraints warn`, the mode and every optical finding as a warning (RT-ARCH-817): a
/// path class over budget or reach, with the wrong fiber type, or with the wrong polarity.
/// Nothing is printed under `strict`, where such a link fails the build.
pub(super) fn print_optical_warnings(budgets: &fabric_model::optical::OpticalBudgets) {
    if budgets.constraints != fabric_model::optical::ConstraintMode::Warn {
        return;
    }
    println!(
        "Constraints: warn (an over-budget, wrong-fiber or wrong-polarity optical link is a warning, not a failure)"
    );
    for message in budgets
        .findings()
        .flat_map(fabric_model::optical::OpticalClass::finding_messages)
    {
        println!("warning: {message}");
    }
}

/// Under `--constraints warn`, every latency domain over its bound as a warning (RT-ARCH-818);
/// nothing is printed under `strict`, where such a domain fails the build. A domain whose result
/// is unknown is not a warning: it is in the persisted result, never a pass.
pub(super) fn print_latency_warnings(bounds: &fabric_model::latency::LatencyBounds) {
    if bounds.constraints != fabric_model::optical::ConstraintMode::Warn {
        return;
    }
    for message in bounds.messages() {
        println!("warning: {message}");
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cmd_validate(
    input: &Path,
    checks_filter: Option<String>,
    denied_warning_check_names: &[String],
    format: ValidateFormat,
    temp_root: Option<&Path>,
    authority_policy: AuthorityPolicy,
    constraints: fabric_model::optical::ConstraintMode,
    sources: Option<&Path>,
) -> Result<()> {
    // `--checks list` only prints the registry's names: no design, no elaborator.
    if parse_check_filter(checks_filter.as_deref()).as_deref() == Some(&["list".to_owned()][..]) {
        println!("Valid check names (a --checks name matches every check whose name contains it):");
        for name in known_check_names() {
            println!("  {name}");
        }
        for name in [
            fabric_validate::graph::FabricOnlyNMinus1Resilience::DESCRIPTOR.name(),
            fabric_validate::graph::FabricOnlyNMinus1PerNicResilience::DESCRIPTOR.name(),
        ] {
            println!("  {name}    (opt-in: selected only by its full name)");
        }
        return Ok(());
    }
    info!("Validating topology from {:?}", input);
    validate_warning_denial_names(denied_warning_check_names)?;

    let explicit_term = crate::term_graph::explicit_term_model_dir(input);
    if explicit_term.is_some() || (input.is_dir() && is_sealed_term_model(input)?) {
        return validate_term_model(
            explicit_term.unwrap_or(input),
            sources,
            checks_filter.as_deref(),
            denied_warning_check_names,
            format,
            authority_policy,
            constraints,
        );
    }
    if input.is_dir() {
        anyhow::ensure!(
            sources.is_none(),
            "--sources is for a sealed term model (a directory with model.sqlite); {} is not one",
            input.display()
        );
        return Err(unsupported_input_error("validate", input));
    }
    if !is_verilog_project(input) {
        return Err(unsupported_input_error("validate", input));
    }
    anyhow::ensure!(
        sources.is_none(),
        "--sources is for a sealed term model (a directory with model.sqlite); {} is not one",
        input.display()
    );

    let scratch = tempdir_for_graph(temp_root)?;
    let staged = scratch.path().join("source.graph");
    let filter = parse_check_filter(checks_filter.as_deref());
    if let Some(names) = filter.as_deref() {
        validate_check_filter_names(names)?;
    }
    let built = build_physical_archive(input, &staged, false, authority_policy, constraints);
    let needs_projection = filter
        .iter()
        .flatten()
        .any(|name| super::validate_term::graph_only_checks().contains(&name.as_str()));
    let checks = match built {
        Ok(built)
            if authority_policy != AuthorityPolicy::RequireChecked
                && !needs_projection
                && !built.checks.has_component_disclosures =>
        {
            // Read the clauses from the private snapshot this validation just published.
            let db = rusqlite::Connection::open_with_flags(
                staged.join(fabric_engine::model_store::MODEL_FILE),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let replay = fabric_engine::model_store::physical::replay_authored_clauses(&db)?;
            Some((built.checks, Some(replay), None))
        }
        Ok(_) => None,
        Err(error) => match error.downcast::<crate::snapshot_compiler::FailedChecks>() {
            Ok(failed) => Some((failed.checks, None, failed.component_disclosures)),
            Err(error) => return authoring_error_of_validate(format, error),
        },
    };
    if let Some((checks, authored_replay, components)) = checks {
        let report = apply_check_filter(checks.report, filter.as_deref())?;
        let mut disclosures = Disclosures {
            producer: checks.producer,
            authored_replay,
            ..Default::default()
        };
        if let Some(components) = components {
            disclosures.read_components(components, format)?;
        }
        return show_validation(
            &report,
            disclosures,
            &checks.optical,
            checks.latency.as_ref(),
            checks.pin_lines,
            format,
            AuthorityOutcome::new(authority_policy, EvidenceLevel::DiagnosticOnly),
            denied_warning_check_names,
            true,
        );
    }
    validate_term_dir(
        &staged,
        None,
        checks_filter.as_deref(),
        denied_warning_check_names,
        format,
        authority_policy,
        constraints,
        Some(input),
    )
}

/// A failed compile of `validate <design.v>`: every machine format gets the authoring-error
/// document; only text leaves the failure to the error line.
fn authoring_error_of_validate(format: ValidateFormat, error: anyhow::Error) -> Result<()> {
    if format != ValidateFormat::Text {
        println!(
            "{}",
            serde_json::to_string_pretty(&fabric_engine::verilog_diagnostics::authoring_error(
                &error
            ))?
        );
    }
    Err(error)
}

/// Report every authored power budget, then authored stand-ins (so they are
/// never read as known hardware), omitted parts (so nothing is undercounted)
/// and accepted isolation findings; the same summaries back
/// `computwin target describe`.
pub(super) fn print_disclosures(disclosures: &Disclosures) -> Result<()> {
    if let Some(replay) = &disclosures.authored_replay {
        let mut unsupported = std::collections::BTreeMap::new();
        for clause in &replay.unsupported_clauses {
            *unsupported.entry(&clause.rule).or_insert(0usize) += 1;
        }
        for (rule, count) in unsupported {
            println!("Saved clause replay does not support {count} {rule} clause(s). See --format json for targets and source locations.");
        }
    }
    let stand_ins = match &disclosures.stand_in_summary {
        Some(summary) => summary.lines(),
        None => fabric_model::stand_ins::summarize(&disclosures.stand_ins)
            .map_err(anyhow::Error::msg)?
            .map(|summary| summary.lines())
            .unwrap_or_default(),
    };
    let omissions = match &disclosures.omission_summary {
        Some(summary) => summary.lines(),
        None => fabric_model::omissions::summarize(&disclosures.omissions)
            .map_err(anyhow::Error::msg)?
            .map(|summary| summary.lines())
            .unwrap_or_default(),
    };
    print_power_budgets(&disclosures.producer.power_budgets);
    for line in stand_ins
        .into_iter()
        .chain(omissions)
        .chain(fabric_model::isolation::lines(
            &disclosures.producer.isolation_findings,
        ))
    {
        println!("{line}");
    }
    Ok(())
}

/// Report every authored power budget. Admission already rejects budgets over
/// their cap; this makes the assessed headroom visible, and flags a budget
/// whose use is above `fabric_model::power::POWER_BUDGET_NEAR_CAP_PERCENT` of
/// its cap (a reporting heuristic, not a hardware rating).
fn print_power_budgets(budgets: &[fabric_model::power::PowerBudgetDisclosure]) {
    for line in fabric_model::power::lines(budgets) {
        println!("{line}");
    }
}

pub(crate) fn tempdir_for_graph(temp_root: Option<&Path>) -> Result<tempfile::TempDir> {
    match temp_root {
        Some(root) => {
            std::fs::create_dir_all(root).with_context(|| {
                format!("Failed to create temp root directory {}", root.display())
            })?;
            tempfile::Builder::new()
                .prefix("fabric-validate-")
                .tempdir_in(root)
                .with_context(|| {
                    format!(
                        "Failed to create temp graph directory in {}",
                        root.display()
                    )
                })
        }
        None => tempfile::tempdir().context("Failed to create temp directory"),
    }
}

#[cfg(test)]
pub(crate) fn build_validation_graph(
    fabric: &fabric_model::FabricDef,
    reachability_scope: fabric_graph::ReachabilityScopeContract,
    temp_root: Option<&Path>,
) -> Result<(tempfile::TempDir, FabricGraph)> {
    let tmp = tempdir_for_graph(temp_root)?;
    let graph_path = tmp.path().join("validate.graph");

    let cardinality = fabric_engine::graph_lowering_cardinality(fabric)
        .context("failed to compute exact GraphIR cardinality")?;
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };

    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &graph_path,
        metadata,
        cardinality.num_cables,
    )
    .context("Failed to create graph builder")?;
    fabric_engine::lower_fabric_to_graph(fabric, reachability_scope, &mut builder)
        .context("Failed to lower typed topology to GraphIR")?;
    builder.finish().context("Failed to finalize graph")?;

    let graph = FabricGraph::open(&graph_path).context("Failed to open built graph")?;
    Ok((tmp, graph))
}

/// The native system model's complete typed fabric, the only input the
/// design checks need. Native models carry no authored intent predecessor.
#[cfg(test)]
pub(crate) struct DesignCheckInputs<'a> {
    pub(crate) fabric: &'a fabric_model::FabricDef,
    /// The producer's accepted isolation findings and power budgets.
    pub(crate) producer: &'a fabric_model::disclosures::ProducerDisclosures,
}

#[cfg(test)]
impl<'a> DesignCheckInputs<'a> {
    fn into_verifier(self) -> fabric_verify::design_validation::DesignCheckInputs<'a> {
        fabric_verify::design_validation::DesignCheckInputs {
            fabric: self.fabric,
            producer: self.producer,
        }
    }
}

#[cfg(test)]
pub(crate) struct PreparedDesignValidation {
    pub(crate) report: fabric_validate::ValidationReport,
    pub(crate) graph: FabricGraph,
}

#[cfg(test)]
fn validation_reachability_scope(
    inputs: &DesignCheckInputs<'_>,
) -> Result<fabric_graph::ReachabilityScopeContract> {
    fabric_engine::native_reachability_scope_contract(inputs.fabric)
        .context("failed to construct native validation reachability scope")
}

/// Run the exact check set `computwin validate` runs against a native system
/// model's fabric: `fabric_validate`'s graph check families and
/// `fabric_verify::invariants::check_all_fabricdef_invariants`.
///
/// This is the single source of truth for `validate`, `build`, `design` and
/// `view`, so "does `validate` pass" and "does the gate pass" can never
/// disagree: all read `report.passed`, i.e. `failed_errors == 0`. Warning-level
/// findings never block any of them.
#[cfg(test)]
pub(crate) fn run_design_checks(
    inputs: DesignCheckInputs,
    checks_filter: Option<&str>,
    temp_root: Option<&Path>,
) -> Result<fabric_validate::ValidationReport> {
    Ok(
        run_design_checks_retaining_graph(inputs, checks_filter, temp_root)?
            .0
            .report,
    )
}

/// `run_design_checks` that also returns the graph it lowered and the temporary directory that
/// holds it, for a caller that certifies that graph.
#[cfg(test)]
fn run_design_checks_retaining_graph(
    inputs: DesignCheckInputs,
    checks_filter: Option<&str>,
    temp_root: Option<&Path>,
) -> Result<(PreparedDesignValidation, tempfile::TempDir)> {
    // One preparation of the fabric's internal topology serves the cardinality pass, the
    // lowering and every check below (RT-ARCH-760).
    let fabric = inputs.fabric;
    let _topology = fabric.topology_scope();
    let reachability_scope = validation_reachability_scope(&inputs)?;
    let (tmp, graph) =
        build_validation_graph(inputs.fabric, reachability_scope.clone(), temp_root)?;
    let prepared = run_design_checks_with_graph(inputs, checks_filter, graph, reachability_scope)?;
    Ok((prepared, tmp))
}

/// Validate an already-built graph and retain that exact handle for a checked
/// artifact producer. This prevents `build` from lowering, reopening, and
/// digesting a second GraphIR after its validation gate has already done so.
#[cfg(test)]
pub(crate) fn run_design_checks_with_graph(
    inputs: DesignCheckInputs<'_>,
    checks_filter: Option<&str>,
    graph: FabricGraph,
    reachability_scope: fabric_graph::ReachabilityScopeContract,
) -> Result<PreparedDesignValidation> {
    run_design_checks_with_graph_for_terms(inputs, checks_filter, graph, reachability_scope, None)
}

#[cfg(test)]
pub(crate) fn run_design_checks_with_graph_for_terms(
    inputs: DesignCheckInputs<'_>,
    checks_filter: Option<&str>,
    graph: FabricGraph,
    reachability_scope: fabric_graph::ReachabilityScopeContract,
    bridge_unavailability: Option<&str>,
) -> Result<PreparedDesignValidation> {
    let validation_started = Instant::now();
    let filter_set = parse_check_filter(checks_filter);
    if let Some(filter_set) = filter_set.as_deref() {
        validate_check_filter_names(filter_set)?;
    }
    let _ = reachability_scope;
    let (mut report, prepared_graph) =
        fabric_verify::design_validation::with_design_validation_for_terms(
            inputs.into_verifier(),
            graph,
            DesignValidationOptions {
                fabric_only_n_minus_1: opt_in_fabric_n_minus_1_requested(filter_set.as_deref()),
                fabric_only_n_minus_1_per_nic: opt_in_fabric_n_minus_1_per_nic_requested(
                    filter_set.as_deref(),
                ),
            },
            bridge_unavailability,
            |report| report.into_display_report(),
        )?;
    report.set_duration_ms(
        validation_started
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64,
    );
    let report = apply_check_filter(report, filter_set.as_deref())?;
    Ok(PreparedDesignValidation {
        report,
        graph: prepared_graph,
    })
}

/// The failed Error findings of a report with their messages, for a command that prints no
/// rows. Warnings and informational findings are not failures and are left out.
pub(crate) fn summarize_failed_report(report: &fabric_validate::ValidationReport) -> String {
    let failed: Vec<String> = report
        .checks()
        .iter()
        .filter(|check| !check.passed && check.severity == fabric_validate::CheckSeverity::Error)
        .map(|check| format!("{}: {}", check.check_name(), check.message))
        .collect();
    if failed.is_empty() {
        "validation failed without failed check details".to_string()
    } else {
        failed.join("; ")
    }
}

/// The failing rules of a report with the number of failed rows of each, for the closing error
/// line of `validate`, which has already printed every row (RT-ARCH-808).
pub(crate) fn summarize_failing_rules(report: &fabric_validate::ValidationReport) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for check in report
        .checks()
        .iter()
        .filter(|check| !check.passed && check.severity == fabric_validate::CheckSeverity::Error)
    {
        *counts.entry(check.check_name()).or_default() += 1;
    }
    if counts.is_empty() {
        return "validation failed without failed check details".to_string();
    }
    let rules: Vec<String> = counts
        .iter()
        .map(|(name, count)| format!("{name} ({count} failed)"))
        .collect();
    format!("{}; the rows above give the detail", rules.join(", "))
}

pub(crate) fn declared_system_model_format(
    graph_dir: &Path,
) -> Result<Option<PersistedModelFormat>> {
    if let Ok(bytes) = std::fs::read(graph_dir.join(GRAPH_AUTHORITY_METADATA_PATH)) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(format) = value.get("system_model_format") {
                return serde_json::from_value(format.clone())
                    .map(Some)
                    .context("unsupported or malformed native system model format marker");
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) fn cmd_validate_graph_oracle(
    archive: &Path,
    checks_filter: Option<&str>,
    denied_warning_check_names: &[String],
    format: ValidateFormat,
    authority_policy: AuthorityPolicy,
) -> Result<()> {
    validate_warning_denial_names(denied_warning_check_names)?;
    let dir = term_model_input_dir(archive)?.unwrap_or(archive);
    let (seal, db) = crate::term_graph::verify_model_pair_with(
        dir,
        "validate",
        fabric_engine::model_store::physical::open_sealed,
    )?;
    let evidence_level = authority_for_seal(dir, &seal)?;
    let stored = std::sync::Arc::new(fabric_engine::model_store::physical::load_for_graph(&db)?);
    let fabric = fabric_engine::build::expand::expand_stored(&stored)?;
    let (_graph_dir, graph) = crate::term_query_graph::open(stored.clone())?;
    let scope = fabric_engine::native_reachability_scope_contract(&fabric)?;
    let producer = stored.disclosures()?;
    let prepared = run_design_checks_with_graph(
        verilog_check_inputs(&fabric, &producer),
        checks_filter,
        graph,
        scope,
    )?;
    let report = prepared.report;
    let mut disclosures = Disclosures::new(&fabric, producer);
    disclosures.authored_replay =
        Some(fabric_engine::model_store::physical::replay_authored_clauses(&db)?);
    let optical: fabric_model::optical::OpticalBudgets = stored
        .producer
        .get("optical_budgets")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let latency: Option<fabric_model::latency::LatencyBounds> = stored
        .producer
        .get("latency_bounds")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?;
    show_validation(
        &report,
        disclosures,
        &optical,
        latency.as_ref(),
        Vec::new(),
        format,
        AuthorityOutcome::new(authority_policy, evidence_level),
        denied_warning_check_names,
        false,
    )
}

pub(super) fn print_text_report_details(report: &fabric_validate::ValidationReport) {
    println!();
    let print_check = |check: &fabric_validate::CheckResult| {
        let icon = if check.passed {
            "\u{2713}"
        } else {
            match check.severity {
                fabric_validate::CheckSeverity::Error => "\u{2717}",
                fabric_validate::CheckSeverity::Warning => "\u{26a0}",
                _ => "\u{2139}",
            }
        };
        let severity = if check.passed {
            "PASS"
        } else {
            match check.severity {
                fabric_validate::CheckSeverity::Error => "FAIL",
                fabric_validate::CheckSeverity::Warning => "WARN",
                _ => "INFO",
            }
        };
        println!(
            "  {} {:<45} {}  ({})",
            icon,
            check.check_name(),
            severity,
            check.message
        );
    };
    for check in report.checks() {
        print_check(check);
    }
    if let Some(filter) = report.display_filter() {
        println!();
        println!(
            "  Display filter: {} (checks and compact metadata only; verdict and totals remain full)",
            filter.join(", "),
        );
    }
    if !report.finding_categories().is_empty() {
        println!();
        if report.display_filter().is_some() {
            println!(
                "  Exact finding categories: {} selected invariant/severity pair(s)",
                report.finding_categories().len(),
            );
        } else {
            println!(
                "  Exact finding categories: {} invariant/severity pair(s)",
                report.finding_categories().len(),
            );
        }
        for category in report.finding_categories() {
            println!(
                "    {} {:?}: {} instance(s), first_sequence={}",
                category.check_name, category.severity, category.count, category.first_sequence,
            );
        }
    }
    if !report.finding_groups().is_empty() {
        println!();
        let selected_instances = report
            .finding_groups()
            .iter()
            .try_fold(0u64, |total, group| total.checked_add(group.count));
        match (report.display_filter().is_some(), selected_instances) {
            (true, Some(selected_instances)) => println!(
                "  Exact grouped findings: {} selected group(s), {} selected instance(s); full report has {} grouped instance(s)",
                report.finding_groups().len(),
                selected_instances,
                report.summary().grouped_findings,
            ),
            (false, Some(selected_instances)) => println!(
                "  Exact grouped findings: {} group(s), {} instance(s)",
                report.finding_groups().len(),
                selected_instances,
            ),
            (_, None) => println!(
                "  Exact grouped findings: invalid selected-instance count overflow; full report has {} grouped instance(s)",
                report.summary().grouped_findings,
            ),
        }
        for group in report.finding_groups() {
            println!(
                "    group {} {} {:?}: {} instance(s), first_sequence={}, evidence={}",
                group.group_id,
                group.check_name,
                group.severity,
                group.count,
                group.first_sequence,
                group.evidence,
            );
        }
    }
}

/// The authority line of a validate run. `policy_satisfied` is printed when the run passed, or
/// when the policy is the unmet part; a failed run never reads "policy_satisfied=true"
/// (RT-ARCH-808).
pub(super) fn print_authority_line(verdict: &Verdict) {
    let authority = verdict.authority;
    if verdict.passed || !authority.policy_satisfied {
        println!(
            "Authority: policy={}, evidence_level={}, policy_satisfied={}",
            authority.policy.as_str(),
            authority.evidence_level.as_str(),
            authority.policy_satisfied
        );
    } else {
        println!(
            "Authority: policy={}, evidence_level={}",
            authority.policy.as_str(),
            authority.evidence_level.as_str()
        );
    }
}

/// Any warning denial, then the result line for the run's one verdict, naming each unmet part
/// when it fails. Last in the output (RT-ARCH-808).
pub(super) fn print_verdict(report: &fabric_validate::ValidationReport, verdict: &Verdict) {
    if let Some(warning_denial) = verdict.warning_denial {
        println!();
        print_warning_denial(warning_denial);
    }
    println!();
    print_result_line(report, verdict.passed, &verdict.reasons(report));
}

fn print_result_line(report: &fabric_validate::ValidationReport, passed: bool, reasons: &[String]) {
    let reasons = if reasons.is_empty() {
        String::new()
    } else {
        format!(": {}", reasons.join("; "))
    };
    println!(
        "Result: {} ({} passed, {} info, {} warnings, {} errors) in {}ms{reasons}",
        if passed { "PASS" } else { "FAIL" },
        report.summary().passed,
        report.summary().failed_informational,
        report.summary().failed_warnings,
        report.summary().failed_errors,
        report.duration_ms(),
    );
}

/// The check report of a command with no authority or denial policy.
pub(crate) fn print_text_report(report: &fabric_validate::ValidationReport) {
    print_text_report_details(report);
    println!();
    print_result_line(report, report.passed(), &[]);
}

#[cfg(test)]
mod topology_preparation_tests {
    use super::*;

    /// RT-ARCH-760: one validate of one design prepares the internal topology a fixed small
    /// number of times, whatever the number of passes that need it. Each preparation is a
    /// whole-model traversal (about 4.5 s on hyperscale-200mw).
    #[test]
    fn validate_prepares_the_internal_topology_a_bounded_number_of_times() {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/nvl72-one-rack/design.v");
        let start = fabric_model::internal_topology::topology_preparations();
        cmd_validate(
            &input,
            None,
            &[],
            ValidateFormat::Text,
            None,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
            None,
        )
        .unwrap();
        let end = fabric_model::internal_topology::topology_preparations();
        assert!(end - start <= 3, "validate prepared {} times", end - start);
    }

    /// What one command did, read from the counters before and after it. The counters are
    /// per-thread: each is the sum over every thread of the pool the command ran in, so work a
    /// pool thread does (a check moved off the calling thread by RT-ARCH-846) is counted too.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Work {
        lowerings: usize,
        graph_opens: usize,
        lower_validations: usize,
        receipt_digests: usize,
        root_obligations: usize,
        route_projections: usize,
        /// Whole-model traversals of the internal topology (the NVLink projection's input).
        topology_preparations: usize,
    }

    /// The calling thread's counters.
    fn counters(graph: &str) -> [usize; 7] {
        [
            fabric_engine::graph_lowerings_started(),
            fabric_graph::opens_started(graph),
            fabric_trust::lower_validations_run(),
            fabric_trust::receipt_digests_computed(),
            fabric_trust::root_obligation_runs(),
            fabric_engine::physical_routes::projection_builds(),
            fabric_model::internal_topology::topology_preparations(),
        ]
    }

    /// The counters summed over every thread of `pool`.
    fn pool_counters(pool: &rayon::ThreadPool, graph: &str) -> [usize; 7] {
        pool.broadcast(|_| counters(graph))
            .into_iter()
            .fold([0; 7], |mut total, each| {
                for (sum, count) in total.iter_mut().zip(each) {
                    *sum += count;
                }
                total
            })
    }

    /// `graph` names the directory of the graph the command lowers or reopens. The command runs
    /// in a dedicated pool of `threads` threads.
    fn measured_in(threads: usize, graph: &str, command: impl FnOnce() + Send) -> Work {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let before = pool_counters(&pool, graph);
        pool.install(command);
        let after = pool_counters(&pool, graph);
        let d = |i: usize| after[i] - before[i];
        Work {
            lowerings: d(0),
            graph_opens: d(1),
            lower_validations: d(2),
            receipt_digests: d(3),
            root_obligations: d(4),
            route_projections: d(5),
            topology_preparations: d(6),
        }
    }

    fn checked_design() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/nvl72-one-rack/design.v")
    }

    #[test]
    fn ordinary_source_validation_uses_the_fresh_term_report_without_graphir() {
        let input = checked_design();
        let work = measured_in(1, "term.graph", || {
            let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
            cmd_validate(
                &input,
                None,
                &[],
                ValidateFormat::Text,
                None,
                AuthorityPolicy::DiagnosticReview,
                Default::default(),
                None,
            )
            .unwrap();
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                expansions
            );
        });
        assert_eq!(
            (work.lowerings, work.graph_opens, work.lower_validations),
            (0, 0, 0),
            "{work:?}"
        );
    }

    #[test]
    fn validate_require_checked_keeps_preparation_bounded() {
        let input = checked_design();
        let term_totals = [1, 8].map(|threads| {
            let work = measured_in(threads, "validate.graph", || {
                cmd_validate(
                    &input,
                    None,
                    &[],
                    ValidateFormat::Text,
                    None,
                    AuthorityPolicy::RequireChecked,
                    Default::default(),
                    None,
                )
                .unwrap();
            });
            assert_eq!(
                (work.lowerings, work.graph_opens, work.lower_validations),
                (0, 0, 0),
                "{threads} threads: {work:?}"
            );
            assert_eq!(work.route_projections, 0, "{threads} threads: {work:?}");
            assert!(
                work.topology_preparations <= 13,
                "{threads} threads: {work:?}"
            );
            work
        });
        assert_eq!(term_totals[0], term_totals[1], "{term_totals:?}");
    }

    #[test]
    fn checked_build_opens_and_validates_without_companion_graph() {
        let totals = [1, 8].map(checked_build_and_reopen);
        assert_eq!(totals[0], totals[1], "{totals:?}");
    }

    #[test]
    fn checked_compilation_still_replays_the_sources() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
        let scratch = tempfile::tempdir().unwrap();
        for file in ["design.v", "design.json", "devices.json"] {
            std::fs::copy(fixture.join(file), scratch.path().join(file)).unwrap();
        }
        let input = scratch.path().join("design.v");
        let graph = scratch.path().join("direct.graph");
        cmd_build(
            &input,
            &graph,
            false,
            AuthorityPolicy::RequireChecked,
            Default::default(),
        )
        .unwrap();
        validate_term_model(
            &graph,
            Some(&input),
            None,
            &[],
            ValidateFormat::Text,
            AuthorityPolicy::RequireChecked,
            Default::default(),
        )
        .unwrap();
        let mut edited = std::fs::read_to_string(&input).unwrap();
        edited.push_str("\n// The content identity changes even though the fabric does not.\n");
        std::fs::write(&input, edited).unwrap();
        let error = validate_term_model(
            &graph,
            Some(&input),
            None,
            &[],
            ValidateFormat::Text,
            AuthorityPolicy::RequireChecked,
            Default::default(),
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("not built from these sources"),
            "{error:#}"
        );
    }

    fn checked_build_and_reopen(threads: usize) -> (Work, Work) {
        let output = tempfile::tempdir().unwrap();
        let graph = output.path().join("cabled.graph");
        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/cutsheet-sample-infer/design.v");
        let work = measured_in(threads, "out.graph", || {
            cmd_build(
                &design,
                &graph,
                false,
                AuthorityPolicy::RequireChecked,
                Default::default(),
            )
            .unwrap();
        });
        assert!(graph.join("model.sqlite").is_file());
        assert!(graph.join("trust/native-design.json").is_file());
        assert_eq!(
            (work.lowerings, work.graph_opens, work.lower_validations),
            (0, 0, 0),
            "{threads} threads: {work:?}"
        );
        assert_eq!(work.topology_preparations, 0, "{work:?}");
        assert_eq!(work.route_projections, 0, "{work:?}");

        let reopen = measured_in(threads, "cabled.graph", || {
            cmd_validate(
                &graph,
                None,
                &[],
                ValidateFormat::Text,
                None,
                AuthorityPolicy::RequireChecked,
                Default::default(),
                None,
            )
            .unwrap();
        });
        assert!(reopen.lowerings <= 1, "{reopen:?}");
        assert_eq!(
            reopen.graph_opens, 0,
            "the published model has no graph to open"
        );
        assert_eq!(reopen.lower_validations, reopen.lowerings, "{reopen:?}");
        assert_eq!(reopen.root_obligations, reopen.lowerings, "{reopen:?}");
        if threads == 1 {
            let certificate = graph.join("trust/native-design.json");
            let original = std::fs::read(&certificate).unwrap();
            let mut forged: serde_json::Value = serde_json::from_slice(&original).unwrap();
            forged["anchor"]["source_digest"] = "0".repeat(64).into();
            std::fs::write(&certificate, serde_json::to_vec(&forged).unwrap()).unwrap();
            let rejected =
                super::super::validate_term::check_term_model_authority(&graph).unwrap_err();
            assert!(
                format!("{rejected:#}").contains("source digest"),
                "{rejected:#}"
            );
            std::fs::write(&certificate, original).unwrap();
            assert_eq!(
                super::super::validate_term::check_term_model_authority(&graph).unwrap(),
                EvidenceLevel::Checked
            );
        }
        (work, reopen)
    }
}
