//! Finite authored choices surround ordinary HDL elaboration; no solver runs in HDL.
use crate::verilog_constraints::ConstraintRejection;
use anyhow::{bail, ensure, Result};
use fabric_verilog::{
    elaborate::{Elaborator, Limits},
    project::{digest, InputDigest, ParameterValue, Project},
    specification::SpecificationRegistry,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

/// Search limits never turn a partial search into a successful preferred model.
#[derive(Debug, Clone)]
pub struct ResolutionLimits {
    pub max_candidates: usize,
    pub max_elapsed: Duration,
    pub elaboration: Limits,
    /// How an assessment of a finished model that fails is treated (RT-ARCH-817). It governs
    /// assessments only; a constraint that decides the model always fails.
    pub constraints: fabric_model::optical::ConstraintMode,
}
impl Default for ResolutionLimits {
    fn default() -> Self {
        Self {
            max_candidates: 4096,
            max_elapsed: Duration::from_secs(300),
            elaboration: Limits::default(),
            constraints: Default::default(),
        }
    }
}

impl ResolutionLimits {
    /// Authored manifest budgets replace the matching caller limits; absent
    /// budgets keep them. A larger budget admits more work, never other facts.
    pub fn with_budgets(&self, budgets: &fabric_verilog::project::ResourceBudgets) -> Self {
        let mut limits = self.clone();
        if let Some(seconds) = budgets.resolution_seconds {
            limits.max_elapsed = Duration::from_secs(seconds);
        }
        if let Some(seconds) = budgets.elaboration_seconds {
            limits.elaboration.timeout = Duration::from_secs(seconds);
        }
        if let Some(bytes) = budgets.elaboration_output_bytes {
            limits.elaboration.max_output_bytes = bytes;
        }
        limits
    }
}

/// A completed candidate verdict. Unknown inputs and interrupted work are not rejections.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateOutcome {
    pub parameters: BTreeMap<String, ParameterValue>,
    pub feasible: bool,
    pub rejection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_failure: Option<fabric_verilog::constraint_diagnostics::ConstraintFailure>,
    /// Per-objective rank vectors in manifest order, only for feasible candidates.
    pub objective_ranks: Option<Vec<Vec<u64>>>,
    /// Accepted RT_CONTRACT_SEVERITY `warning` findings of a feasible
    /// candidate; written only when nonzero (RT-ARCH-765). Fewer findings
    /// rank before the objective ranks.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub isolation_findings: usize,
    /// Constraint warnings of a feasible candidate under `--constraints warn`
    /// (RT-ARCH-814 decision 27): over-budget optical links plus over-bound
    /// latency domains, see [`constraint_warnings_of`]. Written only when nonzero,
    /// so strict builds serialise as before. Fewer warnings rank after fewer
    /// isolation findings and before the objective ranks.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub constraint_warnings: usize,
    /// Complete port-pool assignment of this candidate in canonical slot order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<crate::verilog_constraints::PortChoice>,
    /// Complete permitted rack-unit assignment of this candidate in target order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placements: Vec<crate::verilog_placement_choice::PlacementChoice>,
    /// Complete permitted cable-route assignment of this candidate in cable order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<crate::verilog_route_choice::RouteChoice>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl CandidateOutcome {
    /// Only a decided hard constraint rejects a candidate. An unsupported shape, tool
    /// error or exhausted budget must retain its original non-semantic outcome.
    pub fn rejected(
        parameters: &BTreeMap<String, ParameterValue>,
        error: anyhow::Error,
    ) -> Result<Self> {
        if crate::build::uncomposed::is_uncomposed(&error) {
            return Err(error);
        }
        let failure = error
            .downcast_ref::<ConstraintRejection>()
            .map(|f| &f.0)
            .or_else(|| {
                error
                    .downcast_ref::<fabric_verilog::constraints::MissingRequiredTarget>()
                    .map(|f| &f.0)
            });
        let Some(failure) = failure else {
            return Err(error);
        };
        Ok(Self {
            parameters: parameters.clone(),
            feasible: false,
            rejection: Some(format!("{error:#}")),
            constraint_failure: Some(failure.clone()),
            objective_ranks: None,
            isolation_findings: 0,
            constraint_warnings: 0,
            ports: Vec::new(),
            placements: Vec::new(),
            routes: Vec::new(),
        })
    }

    /// Selection order of feasible candidates: feasibility first; then fewest
    /// accepted isolation findings (RT-ARCH-765, a statement about a contract
    /// the author wrote); then fewest constraint warnings (RT-ARCH-814
    /// decision 27); then the least authored objective rank vector. A
    /// preference never outranks a finding.
    pub fn selection_key(&self) -> (usize, usize, &Option<Vec<Vec<u64>>>) {
        (
            self.isolation_findings,
            self.constraint_warnings,
            &self.objective_ranks,
        )
    }
}

/// The constraint warnings of a finished candidate under `--constraints warn`.
/// This is the ONE place assessments contribute to the count; every assessment
/// that `warn` governs (`WARN_GOVERNED_ASSESSMENTS`) adds its findings here and
/// nowhere else. Counted: optical links in over-budget classes (sum of `links`)
/// and latency domains over their bound. Unknown is not a warning. Under
/// `strict` such a candidate is rejected before it is counted, so the count is
/// zero for every feasible strict candidate.
pub fn constraint_warnings_of(
    optical: &fabric_model::optical::OpticalBudgets,
    latency: &fabric_model::latency::LatencyBounds,
) -> usize {
    optical_warnings_of(optical).saturating_add(latency_warnings_of(latency))
}

pub fn optical_warnings_of(optical: &fabric_model::optical::OpticalBudgets) -> usize {
    // Every optical finding counts: over budget or reach, a fiber type mismatch, a wrong polarity.
    let links: u64 = optical.findings().map(|class| class.links).sum();
    usize::try_from(links).unwrap_or(usize::MAX)
}

/// A bound and each spread over its bound count for every represented domain.
fn latency_warnings_of(latency: &fabric_model::latency::LatencyBounds) -> usize {
    use fabric_model::latency::LatencyState;

    latency.domains.iter().fold(0usize, |count, domain| {
        let bound = usize::from(domain.bounded && domain.state == LatencyState::OverBound);
        let warnings = bound + domain.over_spreads().count();
        let instances = usize::try_from(domain.instances).unwrap_or(usize::MAX);
        count.saturating_add(warnings.saturating_mul(instances))
    })
}

/// Evidence that the complete authored finite choice set was considered.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionEvidence {
    pub candidates: Vec<CandidateOutcome>,
    pub selected: BTreeMap<String, ParameterValue>,
    pub objectives: Vec<String>,
    /// Selected terminal for every declared selectable pool slot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_ports: Vec<crate::verilog_constraints::PortChoice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_preference_assessments: Vec<crate::verilog_constraints::PortPreferenceAssessment>,
    /// Selected start unit for every target with permitted rack-unit alternatives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_placements: Vec<crate::verilog_placement_choice::PlacementChoice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placement_preference_assessments:
        Vec<crate::verilog_placement_choice::PlacementPreferenceAssessment>,
    /// Selected route for every cable with permitted `RT_REQUIRED_ROUTE` alternatives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_routes: Vec<crate::verilog_route_choice::RouteChoice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub route_preference_assessments: Vec<crate::verilog_route_choice::RoutePreferenceAssessment>,
}

impl ResolutionEvidence {
    /// The recorded canonical optimum: the first feasible candidate with the
    /// least selection key (fewest accepted isolation findings, then fewest
    /// constraint warnings, then least objective ranks).
    pub fn canonical_optimum(&self) -> Option<&CandidateOutcome> {
        let mut best: Option<&CandidateOutcome> = None;
        for candidate in self.candidates.iter().filter(|c| c.feasible) {
            if best.is_none_or(|b| candidate.selection_key() < b.selection_key()) {
                best = Some(candidate);
            }
        }
        best
    }
}

/// Distinguish an exhaustively proven absence of feasible designs from a budget stop.
#[derive(Debug)]
pub enum ResolutionFailure {
    Infeasible(Vec<CandidateOutcome>),
    ResourceLimit(String),
    Watchdog(String),
}
impl std::fmt::Display for ResolutionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Infeasible(candidates) => {
                write!(
                    f,
                    "infeasible: all {} authored parameter assignments violate hard constraints",
                    candidates.len()
                )?;
                if let Some(reason) = candidates
                    .first()
                    .and_then(|candidate| candidate.rejection.as_deref())
                {
                    write!(f, "; first rejection: {reason}")?;
                    // XIAO w2 (RT-ARCH-771): name the rejected candidate
                    // unless the reason already does.
                    if let Some(label) = searched_candidate_labels(candidates)
                        .into_iter()
                        .next()
                        .flatten()
                        .filter(|label| !reason.contains(&format!("candidate {label}")))
                    {
                        write!(f, " (candidate {label})")?;
                    }
                }
                Ok(())
            }
            Self::Watchdog(message) => write!(
                f,
                "resolution watchdog expired: {message}; environment failure, no final model published"
            ),
            Self::ResourceLimit(message) => write!(
                f,
                "resolution budget exceeded: {message}; no final model published"
            ),
        }
    }
}
impl std::error::Error for ResolutionFailure {}

/// A typed budget stop anywhere in a lowering error: Tcl constraint limits
/// (memory, output, commands, script bytes) or elaboration limits
/// (output, depth, instances). Watchdogs are never design budget stops.
pub(crate) fn is_budget_stop(error: &anyhow::Error) -> bool {
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    let resolution = matches!(
        error.downcast_ref::<ResolutionFailure>(),
        Some(ResolutionFailure::ResourceLimit(_))
    );
    let elaboration = error
        .downcast_ref::<fabric_verilog::elaborate::ElaborationBudgetExceeded>()
        .is_some();
    let constraint = error
        .downcast_ref::<ConstraintFailure>()
        .is_some_and(|failure| failure.class == ConstraintFailureClass::ResourceLimit);
    resolution || elaboration || constraint
}

/// The authored library precondition a failed elaboration fired, if any: the
/// single fatal Yosys `hierarchy` error (the native front end synthesizes the same
/// failure) naming an undefined `rt_error_*` guard module (contract §2, finite library meanings). Any other failure is not a
/// guard and keeps its own outcome. Returns the guard name and the exact line.
pub fn fired_library_guard(error: &anyhow::Error) -> Option<(String, String)> {
    let failure = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<fabric_verilog::elaborate::YosysFailure>())?;
    failure.log.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("ERROR: Module `\\")?;
        let (name, tail) = rest.split_once('\'')?;
        let well_formed = name.starts_with("rt_error_")
            && name.len() > "rt_error_".len()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        (well_formed
            && tail.contains(" referenced in module ")
            && tail.ends_with(" is not part of the design."))
        .then(|| (name.to_owned(), line.trim().to_owned()))
    })
}

/// A candidate parameter assignment as `NAME=value, ...` (RT-ARCH-771):
/// integers plain, strings JSON-quoted, never the Rust Debug form.
pub fn candidate_label(assignment: &BTreeMap<String, ParameterValue>) -> String {
    assignment
        .iter()
        .map(|(name, value)| match value {
            ParameterValue::Integer(value) => format!("{name}={value}"),
            ParameterValue::String(value) => {
                format!("{name}={}", serde_json::Value::String(value.clone()))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `NAME=value` label of each candidate of a search, restricted to the
/// parameters whose values differ between candidates (the searched domains;
/// fixed parameters and one-value domains distinguish nothing). `None` for
/// every candidate when nothing varies, because then no search ran
/// (RT-ARCH-771).
pub fn searched_candidate_labels(candidates: &[CandidateOutcome]) -> Vec<Option<String>> {
    let varying: std::collections::BTreeSet<&String> = candidates
        .iter()
        .flat_map(|candidate| candidate.parameters.iter())
        .filter(|(name, value)| {
            candidates
                .iter()
                .any(|other| other.parameters.get(*name) != Some(*value))
        })
        .map(|(name, _)| name)
        .collect();
    candidates
        .iter()
        .map(|candidate| {
            let searched: BTreeMap<String, ParameterValue> = candidate
                .parameters
                .iter()
                .filter(|(name, _)| varying.contains(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            (!searched.is_empty()).then(|| candidate_label(&searched))
        })
        .collect()
}

/// The lowering candidate of a search: the parameter label plus each choice
/// coordinate that varies (nonzero, or with a later alternative). `None` when
/// nothing varies, because then no search ran (RT-ARCH-771).
fn lowering_candidate(
    assignment: &BTreeMap<String, ParameterValue>,
    searched_parameters: bool,
    choices: [(&str, usize, bool); 4],
) -> Option<String> {
    let mut parts = Vec::new();
    if searched_parameters && !assignment.is_empty() {
        parts.push(candidate_label(assignment));
    }
    for (name, ordinal, has_more) in choices {
        if ordinal > 0 || has_more {
            parts.push(format!("{name} choice {ordinal}"));
        }
    }
    if searched_parameters || !parts.is_empty() {
        Some(if parts.is_empty() {
            "with no varying choice".to_owned()
        } else {
            parts.join(", ")
        })
    } else {
        None
    }
}

/// Resolve the selected physical installation and its decision document in one candidate search.
#[allow(clippy::too_many_lines)]
pub(crate) fn resolve_installation(
    project: &Project,
    specifications: &SpecificationRegistry,
    limits: &ResolutionLimits,
) -> Result<(
    crate::model_store::physical::candidate::CandidateInstallation,
    serde_json::Value,
)> {
    use crate::model_store::physical::candidate::{
        lower_installation_candidate, CandidateInstallation,
    };
    let limits = &limits.with_budgets(&project.manifest.resource_budgets);
    let (declared, specification_inputs) = crate::verilog::read_specifications(project)?;
    ensure!(
        declared.components == specifications.components,
        "specification registry differs from declared inputs"
    );
    let mut objectives = BTreeSet::new();
    for objective in &project.manifest.objectives {
        ensure!(
            matches!(
                objective.as_str(),
                "RT_PREFERRED_MODE"
                    | "RT_PREFERRED_CABLE_STOCK"
                    | "RT_PREFERRED_DEVICE"
                    | "RT_PREFERRED_PORT"
                    | "RT_PREFERRED_RACK_U"
                    | "RT_PREFERRED_ROUTE"
            ),
            "unsupported preference objective {objective}"
        );
        ensure!(
            objectives.insert(objective.as_str()),
            "duplicate preference objective {objective}"
        );
    }
    if limits.max_elapsed.is_zero() {
        return Err(ResolutionFailure::Watchdog("zero search watchdog".into()).into());
    }
    if limits.max_candidates == 0 {
        return Err(ResolutionFailure::ResourceLimit("zero search budget".into()).into());
    }
    let assignments = parameter_assignments(project, limits.max_candidates)?;
    let count = assignments.len();
    let started = Instant::now();
    let mut remaining_candidates = limits.max_candidates - count;
    let mut outcomes = Vec::new();
    let mut folded_tile_axes: Vec<(usize, usize, Vec<(Vec<u64>, u128)>)> = Vec::new();
    let mut cand_stock_ranks: Vec<(usize, crate::model_store::resolution_ranks::StockRanks)> =
        Vec::new();
    let mut stock_varies = false;
    let mut snapshot: Option<Vec<InputDigest>> = None;
    let mut winner: Option<(
        usize,
        usize,
        Vec<RankKey>,
        Box<CandidateInstallation>,
        BTreeMap<String, ParameterValue>,
        crate::verilog_placement_choice::PlacementObservation,
        crate::verilog_constraints::PortObservation,
        crate::verilog_route_choice::RouteObservation,
    )> = None;
    let mut probed = Elaborator::default();
    probed.limits = limits.elaboration.clone();
    probed.omit_index_copies = true;
    probed.limits.timeout = probed.limits.timeout.min(limits.max_elapsed);
    if std::env::var("COMPUTWIN_FRONTEND").as_deref() != Ok("native") {
        probed.probe().map_err(|error| {
            if error.is::<fabric_verilog::watchdog::WatchdogExpired>() {
                error.context(ResolutionFailure::Watchdog(
                    "elaborator version probe interrupted".into(),
                ))
            } else if is_budget_stop(&error) {
                error.context(ResolutionFailure::ResourceLimit(
                    "elaborator version probe stopped at a resource budget".into(),
                ))
            } else {
                error
            }
        })?;
    }
    crate::build::bandwidth::with_candidate_budget(limits.max_candidates, || -> Result<()> {
        for assignment in assignments {
            let remaining = limits
                .max_elapsed
                .checked_sub(started.elapsed())
                .filter(|v| !v.is_zero())
                .ok_or_else(|| ResolutionFailure::Watchdog("elapsed-time limit".into()))?;
            let mut elaborator = probed.clone();
            elaborator.limits.timeout = limits.elaboration.timeout.min(remaining);
            let elaborated = elaborator.elaborate_blocks(project, &assignment);
            if !project.manifest.parameter_domains.is_empty() {
                if let Err(error) = &elaborated {
                    if let Some((guard, line)) = fired_library_guard(error) {
                        let mut parameters = project.manifest.parameters.clone();
                        parameters.extend(assignment.clone());
                        outcomes.push(CandidateOutcome {
                            parameters,
                            feasible: false,
                            rejection: Some(format!(
                                "library precondition {guard} rejects candidate {}: {line}",
                                candidate_label(&assignment)
                            )),
                            constraint_failure: None,
                            objective_ranks: None,
                            isolation_findings: 0,
                            constraint_warnings: 0,
                            ports: Vec::new(),
                            placements: Vec::new(),
                            routes: Vec::new(),
                        });
                        continue;
                    }
                }
            }
            let searched = !project.manifest.parameter_domains.is_empty();
            let label = candidate_label(&assignment);
            let mut blocks = elaborated.map_err(|error| {
                if error.is::<fabric_verilog::elaborate::SourceDiagnostic>()
                    || error.is::<fabric_verilog::elaborate::ToolchainError>()
                    || error
                        .chain()
                        .any(|cause| cause.is::<fabric_verilog::project::UnreadableInput>())
                {
                    error
                } else if error.is::<fabric_verilog::watchdog::WatchdogExpired>() {
                    error.context(ResolutionFailure::Watchdog(if searched {
                        format!("elaboration of candidate {label} interrupted")
                    } else {
                        "elaboration interrupted".to_owned()
                    }))
                } else if is_budget_stop(&error) {
                    error.context(ResolutionFailure::ResourceLimit(if searched {
                        format!("elaboration of candidate {label} stopped at a resource budget")
                    } else {
                        "elaboration stopped at a resource budget".to_owned()
                    }))
                } else if searched {
                    error.context(format!(
                        "while elaborating candidate {label}; the search is not proven infeasible"
                    ))
                } else {
                    error
                }
            })?;
            blocks.order_term_cells()?;
            for input in &specification_inputs {
                ensure!(
                    blocks.evidence.inputs.contains(input),
                    "specification input changed after capture: {}",
                    input.path.display()
                );
            }
            if let Some(inputs) = &snapshot {
                ensure!(
                    *inputs == blocks.evidence.inputs,
                    "source inputs changed between parameter candidates"
                );
            } else {
                snapshot = Some(blocks.evidence.inputs.clone());
            }
            let mut ordinal = 0usize;
            let mut evaluated = None;
            'ports: loop {
                let mut placement = 0usize;
                let mut route = 0usize;
                let mut stock = 0usize;
                let port_more = loop {
                    if ordinal > 0 || placement > 0 || route > 0 || stock > 0 {
                        if remaining_candidates == 0 {
                            return Err(ResolutionFailure::ResourceLimit(
                                "port-assignment, placement, route or cable-stock candidates exceed configured maximum"
                                    .into(),
                            )
                            .into());
                        }
                        remaining_candidates -= 1;
                    }
                    if started.elapsed() > limits.max_elapsed {
                        return Err(ResolutionFailure::Watchdog("elapsed-time limit".into()).into());
                    }
                    let ((((result, stocked), observation), placed), routed) =
                        crate::verilog_route_choice::with_route_candidate(route, || {
                            crate::verilog_placement_choice::with_placement_candidate(
                                placement,
                                || {
                                    crate::verilog_constraints::with_port_candidate(ordinal, || {
                                        crate::verilog_link_requests::with_stock_candidate(
                                            stock,
                                            || {
                                                lower_installation_candidate(
                                                    project,
                                                    &blocks,
                                                    specifications,
                                                    limits.constraints,
                                                    &mut evaluated,
                                                )
                                            },
                                        )
                                    })
                                },
                            )
                        });
                    fabric_model::stage_timing::mark("resolve_lowered");
                    let stocked = stocked.unwrap_or_default();
                    let observation = observation.unwrap_or_default();
                    let placed = placed.unwrap_or_default();
                    let routed = routed.unwrap_or_default();
                    if started.elapsed() > limits.max_elapsed {
                        return Err(ResolutionFailure::Watchdog("elapsed-time limit".into()).into());
                    }
                    ensure!(
                        (placed.assessments.is_empty()
                            && placed.term_ranks.as_ref().is_none_or(Vec::is_empty))
                            || objectives.contains("RT_PREFERRED_RACK_U"),
                        "authored preference RT_PREFERRED_RACK_U requires its manifest objective"
                    );
                    ensure!(
                        (routed.assessments.is_empty()
                            && routed.term_ranks.as_ref().is_none_or(Vec::is_empty))
                            || objectives.contains("RT_PREFERRED_ROUTE"),
                        "authored preference RT_PREFERRED_ROUTE requires its manifest objective"
                    );
                    ensure!(
                        observation.assessments.is_empty()
                            || objectives.contains("RT_PREFERRED_PORT"),
                        "authored preference RT_PREFERRED_PORT requires its manifest objective"
                    );
                    let result = match result {
                        Ok(candidate)
                            if !candidate
                                .choice_assessments
                                .contains_key(crate::build::port_pools::FACT) =>
                        {
                            let active_search = lowering_candidate(
                                &assignment,
                                searched,
                                [
                                    ("port", ordinal, observation.has_more),
                                    ("placement", placement, placed.has_more),
                                    ("route", route, routed.has_more),
                                    ("cable-stock", stock, stocked.has_more),
                                ],
                            )
                            .is_some();
                            if active_search {
                                if let Some(words) = crate::build::root_checks::first_violation(
                                    &candidate.checks.invariants,
                                ) {
                                    Err(anyhow::anyhow!(words))
                                } else {
                                    Ok(candidate)
                                }
                            } else {
                                Ok(candidate)
                            }
                        }
                        other => other,
                    };
                    match result {
                        Ok(candidate) => {
                            let candidate = Box::new(candidate);
                            ensure!(
                                candidate.checks.scoped_stock_ranks.is_none()
                                    || objectives.contains("RT_PREFERRED_CABLE_STOCK"),
                                "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                            );
                            for assessment in &candidate.network_preferences {
                                ensure!(
                                    objectives.contains(assessment.property.name()),
                                    "authored preference {} requires its manifest objective",
                                    assessment.property.name()
                                );
                            }
                            let device_assessments =
                                &candidate.checks.device_preference_assessments;
                            ensure!(
                                device_assessments.is_empty()
                                    || objectives.contains("RT_PREFERRED_DEVICE"),
                                "authored device preference requires its manifest objective"
                            );
                            ensure!(
                                (placed.assessments.is_empty()
                                    && placed.term_ranks.as_ref().is_none_or(Vec::is_empty))
                                    || objectives.contains("RT_PREFERRED_RACK_U"),
                                "authored preference RT_PREFERRED_RACK_U requires its manifest objective"
                            );
                            ensure!(
                                (routed.assessments.is_empty()
                                    && routed.term_ranks.as_ref().is_none_or(Vec::is_empty))
                                    || objectives.contains("RT_PREFERRED_ROUTE"),
                                "authored preference RT_PREFERRED_ROUTE requires its manifest objective"
                            );
                            ensure!(
                                observation.assessments.is_empty()
                                    || objectives.contains("RT_PREFERRED_PORT"),
                                "authored preference RT_PREFERRED_PORT requires its manifest objective"
                            );
                            let isolation_findings = candidate
                                .checks
                                .isolation_constraints
                                .as_ref()
                                .map_or(0, |isolation| isolation.findings.len());
                            let optical = &candidate.checks.optical_budgets;
                            let warnings = candidate.checks.latency_bounds.as_ref().map_or_else(
                                || optical_warnings_of(optical),
                                |latency| constraint_warnings_of(optical, latency),
                            );
                            let rank_keys: Vec<RankKey> = project
                                .manifest
                                .objectives
                                .iter()
                                .map(|objective| -> Result<RankKey> {
                                    Ok(match objective.as_str() {
                                        "RT_PREFERRED_DEVICE" => {
                                            RankKey::Flat(device_assessments.ranks())
                                        }
                                        "RT_PREFERRED_CABLE_STOCK" => {
                                            if let Some(ranks) =
                                                &candidate.checks.scoped_stock_ranks
                                            {
                                                if !stock_varies
                                                    && (cand_stock_ranks
                                                        .first()
                                                        .is_some_and(|(_, first)| first != ranks)
                                                        || outcomes
                                                            .iter()
                                                            .filter(|o: &&CandidateOutcome| {
                                                                o.feasible
                                                            })
                                                            .count()
                                                            > cand_stock_ranks.len())
                                                {
                                                    stock_varies = true;
                                                    let axis = project
                                                        .manifest
                                                        .objectives
                                                        .iter()
                                                        .position(|o| {
                                                            o == "RT_PREFERRED_CABLE_STOCK"
                                                        })
                                                        .unwrap_or(0);
                                                    for (prev_idx, prev_ranks) in &cand_stock_ranks
                                                    {
                                                        let expanded =
                                                            prev_ranks.expanded_ranks()?;
                                                        if let Some(Some(obj_ranks)) = outcomes
                                                            .get_mut(*prev_idx)
                                                            .map(|o: &mut CandidateOutcome| {
                                                                &mut o.objective_ranks
                                                            })
                                                        {
                                                            obj_ranks[axis] = expanded.clone();
                                                        }
                                                    }
                                                    if let Some((
                                                        _,
                                                        _,
                                                        prior_keys,
                                                        prior_cand,
                                                        _,
                                                        _,
                                                        _,
                                                        _,
                                                    )) = winner.as_mut()
                                                    {
                                                        if let Some(pr) =
                                                            &prior_cand.checks.scoped_stock_ranks
                                                        {
                                                            prior_keys[axis] =
                                                                RankKey::Flat(pr.expanded_ranks()?);
                                                        }
                                                    }
                                                }
                                                if stock_varies {
                                                    RankKey::Flat(ranks.expanded_ranks()?)
                                                } else {
                                                    RankKey::Flat(Vec::new())
                                                }
                                            } else {
                                                if !stock_varies && !cand_stock_ranks.is_empty() {
                                                    stock_varies = true;
                                                    let axis = project
                                                        .manifest
                                                        .objectives
                                                        .iter()
                                                        .position(|o| {
                                                            o == "RT_PREFERRED_CABLE_STOCK"
                                                        })
                                                        .unwrap_or(0);
                                                    for (prev_idx, prev_ranks) in &cand_stock_ranks
                                                    {
                                                        let expanded =
                                                            prev_ranks.expanded_ranks()?;
                                                        if let Some(Some(obj_ranks)) = outcomes
                                                            .get_mut(*prev_idx)
                                                            .map(|o: &mut CandidateOutcome| {
                                                                &mut o.objective_ranks
                                                            })
                                                        {
                                                            obj_ranks[axis] = expanded.clone();
                                                        }
                                                    }
                                                    if let Some((
                                                        _,
                                                        _,
                                                        prior_keys,
                                                        prior_cand,
                                                        _,
                                                        _,
                                                        _,
                                                        _,
                                                    )) = winner.as_mut()
                                                    {
                                                        if let Some(pr) =
                                                            &prior_cand.checks.scoped_stock_ranks
                                                        {
                                                            prior_keys[axis] =
                                                                RankKey::Flat(pr.expanded_ranks()?);
                                                        }
                                                    }
                                                }
                                                RankKey::Flat(
                                                    candidate
                                                        .network_preferences
                                                        .iter()
                                                        .filter(|assessment| {
                                                            assessment.property.name() == objective
                                                        })
                                                        .map(|assessment| assessment.rank)
                                                        .collect(),
                                                )
                                            }
                                        }
                                        "RT_PREFERRED_MODE" => RankKey::Flat(
                                            candidate
                                                .network_preferences
                                                .iter()
                                                .filter(|assessment| {
                                                    assessment.property.name() == objective
                                                })
                                                .map(|assessment| assessment.rank)
                                                .collect(),
                                        ),
                                        "RT_PREFERRED_PORT" => RankKey::Flat(
                                            observation
                                                .assessments
                                                .iter()
                                                .map(|assessment| assessment.rank)
                                                .collect(),
                                        ),
                                        "RT_PREFERRED_ROUTE" => match &routed.term_ranks {
                                            Some(runs) => RankKey::Tiles(
                                                runs.iter().map(|&(r, c)| (vec![r], c)).collect(),
                                            ),
                                            None => RankKey::Flat(
                                                routed
                                                    .assessments
                                                    .iter()
                                                    .map(|assessment| assessment.rank)
                                                    .collect(),
                                            ),
                                        },
                                        "RT_PREFERRED_RACK_U" => match &placed.term_ranks {
                                            Some(tiles) => RankKey::Tiles(tiles.clone()),
                                            None => RankKey::Flat(
                                                placed
                                                    .assessments
                                                    .iter()
                                                    .map(|assessment| assessment.rank)
                                                    .collect(),
                                            ),
                                        },
                                        _ => RankKey::Flat(Vec::new()),
                                    })
                                })
                                .collect::<Result<Vec<_>>>()?;
                            let cand_idx = outcomes.len();
                            if let Some(ranks) = &candidate.checks.scoped_stock_ranks {
                                cand_stock_ranks.push((cand_idx, ranks.clone()));
                            }
                            let ranks: Vec<Vec<u64>> = rank_keys
                                .iter()
                                .enumerate()
                                .map(|(axis, key)| match key {
                                    RankKey::Flat(v) => v.clone(),
                                    RankKey::Tiles(tiles) => {
                                        if !tiles.is_empty() {
                                            folded_tile_axes.push((cand_idx, axis, tiles.clone()));
                                        }
                                        Vec::new()
                                    }
                                })
                                .collect();
                            outcomes.push(CandidateOutcome {
                                parameters: blocks.evidence.parameters.clone(),
                                feasible: true,
                                rejection: None,
                                constraint_failure: None,
                                objective_ranks: Some(ranks),
                                isolation_findings,
                                constraint_warnings: warnings,
                                ports: observation.choices.clone(),
                                placements: placed.choices.clone(),
                                routes: routed.choices.clone(),
                            });
                            let better = winner.as_ref().is_none_or(|(f, w, r, _, _, _, _, _)| {
                                (isolation_findings, warnings, &rank_keys) < (*f, *w, r)
                            });
                            if better {
                                winner = Some((
                                    isolation_findings,
                                    warnings,
                                    rank_keys,
                                    candidate,
                                    blocks.evidence.parameters.clone(),
                                    placed.clone(),
                                    observation.clone(),
                                    routed.clone(),
                                ));
                            }
                            if objectives.is_empty() && isolation_findings == 0 && warnings == 0 {
                                break 'ports;
                            }
                        }
                        Err(error) => {
                            match CandidateOutcome::rejected(&blocks.evidence.parameters, error) {
                                Ok(mut candidate) => {
                                    candidate.ports = observation.choices.clone();
                                    candidate.placements = placed.choices.clone();
                                    candidate.routes = routed.choices.clone();
                                    outcomes.push(candidate);
                                }
                                Err(error) => {
                                    let candidate = lowering_candidate(
                                        &assignment,
                                        searched,
                                        [
                                            ("port", ordinal, observation.has_more),
                                            ("placement", placement, placed.has_more),
                                            ("route", route, routed.has_more),
                                            ("cable-stock", stock, stocked.has_more),
                                        ],
                                    );
                                    let during = candidate.as_ref().map_or_else(
                                        || "lowering".to_owned(),
                                        |candidate| format!("lowering candidate {candidate}"),
                                    );
                                    return Err(
                                        if error.is::<fabric_verilog::elaborate::ToolchainError>() {
                                            error
                                        } else if error
                                            .is::<fabric_verilog::watchdog::WatchdogExpired>()
                                        {
                                            error.context(ResolutionFailure::Watchdog(format!(
                                                "{during} interrupted"
                                            )))
                                        } else if is_budget_stop(&error) {
                                            error.context(ResolutionFailure::ResourceLimit(
                                                format!("{during} stopped at a resource budget"),
                                            ))
                                        } else if let Some(candidate) = candidate {
                                            error.context(format!(
                                                "while lowering candidate {candidate}; not an infeasibility proof"
                                            ))
                                        } else {
                                            error
                                        },
                                    );
                                }
                            }
                        }
                    }
                    if ordinal == 0
                        && placement == 0
                        && route == 0
                        && stock == 0
                        && !objectives.is_empty()
                        && (observation.has_more || placed.has_more)
                    {
                        let port_card = if observation.has_more {
                            observation.total_candidates
                        } else {
                            Some(Some(1))
                        };
                        let rack_card = if placed.has_more {
                            placed.total_candidates
                        } else {
                            Some(Some(1))
                        };
                        if let (Some(p_opt), Some(r_opt)) = (port_card, rack_card) {
                            let total = match (p_opt, r_opt) {
                                (Some(p), Some(r)) => p.checked_mul(r),
                                _ => None,
                            };
                            if total
                                .is_none_or(|total| total > remaining_candidates.saturating_add(1))
                            {
                                return Err(ResolutionFailure::ResourceLimit(
                                    "port-assignment, placement, route or cable-stock candidates exceed configured maximum"
                                        .into(),
                                )
                                .into());
                            }
                        }
                    }
                    if stocked.has_more {
                        stock += 1;
                        continue;
                    }
                    stock = 0;
                    if routed.has_more {
                        route += 1;
                        continue;
                    }
                    route = 0;
                    if !placed.has_more {
                        break observation.has_more;
                    }
                    placement += 1;
                };
                if !port_more {
                    break;
                }
                ordinal += 1;
            }
        }
        Ok(())
    })?;
    fabric_model::stage_timing::mark("resolve_loop_done");
    for input in snapshot.as_deref().unwrap_or_default() {
        ensure!(
            digest(&input.path)? == *input,
            "source input changed during candidate search: {}",
            input.path.display()
        );
    }
    fabric_model::stage_timing::mark("resolve_inputs_checked");
    if let Some((_, _, _, mut candidate, selected, placements, ports, routes)) = winner {
        let resolution = ResolutionEvidence {
            selected,
            candidates: outcomes,
            objectives: project.manifest.objectives.clone(),
            selected_ports: ports.choices,
            port_preference_assessments: ports.assessments,
            selected_placements: placements.choices,
            placement_preference_assessments: placements.assessments,
            selected_routes: routes.choices,
            route_preference_assessments: routes.assessments,
        };
        let mut document = serde_json::to_value(&resolution)?;
        if !stock_varies {
            if let Some(ranks) = &candidate.checks.scoped_stock_ranks {
                crate::model_store::resolution_ranks::set_stock_axis(&mut document, ranks)?;
            }
        }
        for (cand_idx, axis, tiles) in &folded_tile_axes {
            crate::model_store::resolution_ranks::set_tile_axis(
                &mut document,
                *cand_idx,
                *axis,
                tiles,
            )?;
        }
        if !candidate.network_preferences.is_empty() {
            candidate.choice_assessments.insert(
                "preference_assessments".to_owned(),
                serde_json::to_value(&candidate.network_preferences)?,
            );
        }
        return Ok((*candidate, document));
    }
    bail!(ResolutionFailure::Infeasible(outcomes))
}

/// The complete authored parameter domain in deterministic candidate order.
pub fn parameter_assignments(
    project: &Project,
    max_candidates: usize,
) -> Result<Vec<BTreeMap<String, ParameterValue>>> {
    let count = project
        .manifest
        .parameter_domains
        .values()
        .try_fold(1usize, |count, domain| count.checked_mul(domain.len()))
        .ok_or_else(|| ResolutionFailure::ResourceLimit("candidate cardinality overflow".into()))?;
    if count > max_candidates {
        return Err(ResolutionFailure::ResourceLimit(format!(
            "{count} candidates exceed configured maximum {}",
            max_candidates
        ))
        .into());
    }
    let mut assignments = vec![BTreeMap::new()];
    for (name, domain) in &project.manifest.parameter_domains {
        let mut next = Vec::with_capacity(assignments.len() * domain.len());
        for assignment in assignments {
            for value in domain {
                let mut candidate = assignment.clone();
                candidate.insert(name.clone(), value.clone());
                next.push(candidate);
            }
        }
        assignments = next;
    }
    assignments.sort();
    Ok(assignments)
}

#[derive(Clone, Eq, PartialEq)]
enum RankKey {
    Flat(Vec<u64>),
    Tiles(Vec<(Vec<u64>, u128)>),
}

impl Ord for RankKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Flat(a), Self::Flat(b)) => a.cmp(b),
            (Self::Tiles(a), Self::Tiles(b)) => crate::verilog_route_choice::tile_rle_cmp(a, b),
            (Self::Flat(a), Self::Tiles(b)) => crate::verilog_route_choice::tile_iter_cmp(
                (!a.is_empty()).then_some((a.as_slice(), 1u128)),
                b.iter().map(|(r, c)| (r.as_slice(), *c)),
            ),
            (Self::Tiles(a), Self::Flat(b)) => crate::verilog_route_choice::tile_iter_cmp(
                a.iter().map(|(r, c)| (r.as_slice(), *c)),
                (!b.is_empty()).then_some((b.as_slice(), 1u128)),
            ),
        }
    }
}

impl PartialOrd for RankKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
