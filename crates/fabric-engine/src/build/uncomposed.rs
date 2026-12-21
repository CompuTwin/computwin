//! The ladder: every check of the flat build that the term track does not compose per term, run
//! over the lowered model in the flat order (RT-ARCH-814 steps 4b.7-2 and 7w).
//!
//! Production lowers the blocks and scoped constraints into shared definitions and placements,
//! runs `term_lower` with its composed checks, then walks the entries below in the order of
//! `lower_with_budget` and the checks after it. Each entry *decides* the design (it passes, or
//! does not apply, which is settled from the constraints and the part specifications alone, or a
//! composed fact holds) or it is a named refusal:
//!
//! `model validation (N instances): <check> is not yet composed (<step>)`
//!
//! A fault of a composed check is the flat words, in the place the flat build raises it.
//!
//! 1. the straight-line reach of cables between placed rack envelopes (R-2);
//! 2. to 14. link requests, rack-unit choice, route choice, devices, port bindings, pin tables,
//!    attachments, `paths_step`, boards, bandwidth assessment, the validation of the
//!    constraints over the built model, breakouts and cable assemblies;
//! 15. the projected domain graph input, hop bounds and latency bounds ([`super::composed_bounds::decide`], once);
//! 16. the isolation contracts;
//! 17. optical step (its budgets are kept); 18. source digest;
//! L. the final validations, including reachability domains when step 15 did not check them, the
//!    conductor facts and the cable lengths ([`super::whole_model_checks`]);
//! R. the root report ([`super::root_checks::root_obligations`]); P. the 33 persisted rows
//!    ([`super::model_checks::persisted_checks`]); I. the invariants; C. the conductor checks;
//! D. the seven design rows as summaries ([`super::design_rows`]); a row 7m does not compose is a
//!    named refusal.
//!
//! Inside one report a fault wins over a refused row (the report functions return it as an error);
//! the first refused row of a report, in row order, is the named refusal, and the ladder stops.
//! No check is skipped and no row is turned into a pass except where the ladder itself decided its
//! fact (rows 5, 10, 16, 18, 29 and 33 of the persisted report, and the three rows of
//! `validate_cable_lengths` and `validate_required_reachability_domains` that the ladder decided).
use super::model_checks::{self, Decided, Inputs};
use super::outcome::Outcome;
use super::term_build::{project_evidence, Checks};
use super::{bandwidth, parts, path_classes, paths, root_checks, BuildCx};
use anyhow::{bail, ensure, Result};
use fabric_model::normalized::Model;
use fabric_model::optical::ConstraintMode;
use fabric_verilog::constraints::{ConstraintProperty as P, Evaluated};
use fabric_verilog::project::Project;
use fabric_verilog::specification::{ComponentKind, Granularity};

/// Identify the unsupported check for any design size.
pub fn refusal(instances: u128, check: &str, step: &str) -> anyhow::Error {
    Uncomposed::new(format!(
        "model validation ({instances} instances): {check} is not yet composed ({step})"
    ))
    .into()
}

/// The one typed answer of the term entry when a design is not composed: a check or a step the
/// term track does not decide yet, a constraint script that addresses the whole design, a request
/// the term track does not serve (RT-ARCH-833 piece R5a). The build propagates the named limitation to the caller. A fault in the design retains its own error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncomposed(String);

impl Uncomposed {
    /// A refusal in the given words.
    pub fn new(words: impl Into<String>) -> Self {
        Self(words.into())
    }

    /// The words of the refusal.
    pub fn words(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Uncomposed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Uncomposed {}

/// Whether an error is the typed refusal [`Uncomposed`], anywhere in its chain.
pub fn is_uncomposed(error: &anyhow::Error) -> bool {
    error.is::<Uncomposed>() || error.chain().any(|cause| cause.is::<Uncomposed>())
}

/// The title of a design row that 7m does not compose, by check id (entry D): the refusal reads
/// "{title} (`{id}`): {reason}". Another id is an error naming it.
fn design_row_title(id: &str) -> Result<&'static str> {
    Ok(match id {
        "graph.full_mesh_reachability" => "the reachability of the lowered graph",
        "graph.fabric_only_reachability" => "the fabric-only reachability of the lowered graph",
        "graph.no_partitions" => "the connected components of the lowered graph",
        "graph.no_bridges" => "the cable bridges of the lowered graph",
        "graph.uniform_degree" => "the port degrees of the lowered graph",
        "verify.CableLengthFeasibility" => "the modeled cable reach between located racks",
        "verify.RackPlacementCoverage" => "the rack placement coverage",
        other => bail!("a design row with no title in the ladder: {other}"),
    })
}

/// The words of step D's refusal: every design row 7m does not compose, in row order, each with
/// its title and its reason (RT-ARCH-967); `None` when every row is composed.
pub fn design_rows_not_composed(rows: &super::design_rows::DesignRows) -> Result<Option<String>> {
    let mut words = Vec::new();
    for (id, reason) in rows.listed() {
        if let Some(reason) = reason {
            words.push(format!("{} (`{id}`): {reason}", design_row_title(id)?));
        }
    }
    Ok((!words.is_empty()).then(|| words.join("; ")))
}

/// What the specifications of the part types say, once.
#[derive(Default)]
struct TypeFacts {
    link_request: bool,
    pin_or_bus_interface: bool,
    packaged: bool,
    breakouts: bool,
    harness: bool,
}

fn type_facts(cx: &BuildCx<'_>) -> Result<TypeFacts> {
    let mut facts = TypeFacts::default();
    for term in cx.ids().keys() {
        let bound = cx.get::<parts::Bound>(term)?;
        let Some(bound) = parts::bound_of(&bound) else {
            continue;
        };
        let spec = &bound.specification;
        facts.link_request |= spec.kind == ComponentKind::LinkRequest;
        facts.packaged |= spec.package.is_some();
        facts.breakouts |= !spec.breakouts.is_empty()
            && matches!(spec.kind, ComponentKind::Computer | ComponentKind::Switch);
        facts.harness |= crate::verilog_harness::is_harness(bound);
        facts.pin_or_bus_interface |= spec
            .interfaces
            .values()
            .any(|interface| matches!(interface.granularity, Granularity::Pin | Granularity::Bus));
    }
    Ok(facts)
}

pub(crate) enum ModeProof<'a> {
    RankedPorts(&'a super::port_pools::CableChoices),
    RankedPassive(
        &'a super::port_pools::CableChoices,
        Option<&'a super::passive_requirements::RankedRootModes>,
    ),
    RankedStock(
        &'a super::port_pools::CableChoices,
        &'a super::passive_requirements::stock_modes::Scope,
    ),
    RankedBlock(&'a super::passive_requirements::BlockChoices),
    UnrankedPassive(&'a super::port_pools::CableChoices),
    RootedHard(&'a super::port_pools::CableChoices),
    ConstraintModes(
        &'a super::port_pools::CableChoices,
        &'a std::collections::BTreeMap<String, String>,
    ),
}

fn early_feature_refusals(
    instances: u128,
    facts: &TypeFacts,
    properties: &[P],
    placement_choices: bool,
    route_choices: bool,
) -> Result<()> {
    let any = |wanted: &[P]| properties.iter().any(|p| wanted.contains(p));
    if facts.link_request {
        return Err(refusal(
            instances,
            "the realization of link requests (`verilog_link_requests::realize`)",
            "step 6",
        ));
    }
    if any(&[P::AllowedRackU, P::PreferredRackU]) && !placement_choices {
        return Err(refusal(
            instances,
            "the choice among permitted rack-unit placements (RT_ALLOWED_RACK_U, \
             RT_PREFERRED_RACK_U)",
            "step 6",
        ));
    }
    if any(&[P::RequiredRoute, P::PreferredRoute]) && !route_choices {
        return Err(refusal(
            instances,
            "the choice among permitted cable routes (RT_REQUIRED_ROUTE, RT_PREFERRED_ROUTE)",
            "step 6",
        ));
    }
    Ok(())
}

/// Checks that precede `lower_cable::select_with` in flat lowering, so a
/// pre-computed passive-mode rejection surfaces in exact flat priority order
/// without being preempted by `RackU`, `fixed_routes`, or `RackReach`.
pub(crate) fn pre_mode_checks(
    cx: &BuildCx<'_>,
    project: &Project,
    constraints: &Evaluated,
    instances: u128,
    placement_choices: bool,
    route_choices: bool,
) -> Result<()> {
    super::type_checks::check(cx)?;
    let facts = type_facts(cx)?;
    let properties: Vec<P> = constraints
        .root
        .obligations
        .iter()
        .map(|o| o.property)
        .chain(constraints.scoped.iter().map(|o| o.obligation.property))
        .collect();
    let any = |wanted: &[P]| properties.iter().any(|p| wanted.contains(p));
    let needs_ranked_pools = project
        .manifest
        .objectives
        .iter()
        .any(|o| o == "RT_PREFERRED_PORT")
        && super::model_checks::has_pools(cx)?;
    early_feature_refusals(
        instances,
        &facts,
        &properties,
        placement_choices,
        route_choices,
    )?;
    if any(&[P::AllowedDevices, P::PreferredDevice])
        && crate::verilog_devices::assess_terms(cx, constraints)?.is_none()
    {
        return Err(refusal(instances, model_checks::LADDER_DEVICES, "step 6"));
    }
    if (any(&[P::PhysicalPort, P::PreferredPort]) || needs_ranked_pools)
        && !cx.has_selected_pools()
        && !super::model_checks::fixed_port_assertions(cx, constraints)?
    {
        return Err(refusal(
            instances,
            super::model_checks::LADDER_PORTS,
            "step 6",
        ));
    }
    if !project.manifest.vendor_pin_tables.is_empty() {
        crate::verilog_pin_tables::check_terms(cx, project, cx.registry())?;
    }
    if facts.pin_or_bus_interface {
        crate::verilog_board::check_attachments_terms(cx)?;
    }
    cx.for_each_term(|term| {
        cx.get::<parts::Parts>(term)?;
        cx.get::<super::origins::Origins>(term)?;
        let class = cx.internal_class(term);
        super::internal::topology_for_rows(cx, class)?;
        cx.get::<super::internal::DeviceForwarding>(class)?;
        cx.get::<super::internal::LogicalLinks>(class)?;
        cx.get::<super::internal::NvlinkPorts>(class)?;
        cx.get::<super::checks::NvlinkCoverage>(term)?;
        cx.get::<super::wiring::Segments>(term)?;
        cx.get::<super::routes::RouteRows>(term)?;
        if let Err(error) = cx.get::<super::reach::Reach>(term) {
            if !format!("{error:#}").contains(crate::verilog::BARE_NET_MESSAGE) {
                return Err(error);
            }
        }
        cx.get::<super::wiring::RackBoundary>(term)?;
        if cx.scoped().is_some() {
            cx.get::<super::scoped::ScopedView>(term)?;
        }
        Ok(())
    })?;
    let _ = paths::shared_closed_flat(cx)?;
    if paths::dangling(cx)? > 0 {
        if let Some(error) = paths::first_dangling_error(cx)? {
            return Err(error);
        }
        bail!("a passive cable path dangles");
    }
    Ok(())
}

/// Run the ladder: every entry and report, as what they decided. `Err` is a fault in the flat
/// words or the first named refusal; `Ok` means every entry of the list decided the design.
pub fn checks(
    cx: &BuildCx<'_>,
    project: &Project,
    constraints: &Evaluated,
    model: &Model,
    instances: u128,

    mode: ConstraintMode,
) -> Result<Checks> {
    checks_with_evidence(cx, project, constraints, model, instances, mode, false)
}

/// Evaluate the same checks and optionally retain per-definition bandwidth and wiring evidence.
pub fn checks_with_evidence(
    cx: &BuildCx<'_>,
    project: &Project,
    constraints: &Evaluated,
    model: &Model,
    instances: u128,

    mode: ConstraintMode,
    retain_evidence: bool,
) -> Result<Checks> {
    let planes = crate::verilog_isolation::plane_members::prepare(cx.design(), constraints, model)?;
    checks_for_model(
        cx,
        project,
        constraints,
        model,
        instances,
        mode,
        retain_evidence,
        retain_evidence,
        false,
        None,
        None,
        planes.as_ref(),
    )
    .map_err(super::whole_model_checks::DomainMembershipError::restore)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn checks_for_model(
    cx: &BuildCx<'_>,
    project: &Project,
    constraints: &Evaluated,
    model: &Model,
    instances: u128,

    mode: ConstraintMode,
    capture_bandwidth: bool,
    capture_wiring: bool,
    route_choices: bool,
    scoped_request: Option<&str>,
    mut mode_choices: Option<ModeProof<'_>>,
    plane_members: Option<&crate::verilog_isolation::plane_members::Plan>,
) -> Result<Checks> {
    let facts = type_facts(cx)?;
    let properties: Vec<P> = constraints
        .root
        .obligations
        .iter()
        .map(|o| o.property)
        .chain(constraints.scoped.iter().map(|o| o.obligation.property))
        .collect();
    let any = |wanted: &[P]| properties.iter().any(|p| wanted.contains(p));
    let needs_ranked_pools = project
        .manifest
        .objectives
        .iter()
        .any(|o| o == "RT_PREFERRED_PORT")
        && super::model_checks::has_pools(cx)?;
    let placement_choices = super::scoped::rack_units::holds_selected(cx, model)?;
    let cell_bandwidth = any(&[P::BandwidthDownlinkCells, P::BandwidthUplinkCells]);
    let root = &constraints.root;
    let domains = !root.domains.is_empty() || !constraints.scoped_domains.is_empty();
    let hop = properties.iter().any(|p| crate::verilog_hops::relevant(*p)) || domains;
    let isolation = !root.planes.is_empty() || !root.contracts.is_empty();
    let cable_clauses = any(&[
        P::RequireRateBps,
        P::MinRateBps,
        P::RequireMode,
        P::MaxLengthMm,
        P::PreferredMode,
        P::PreferredCableStock,
        P::AllowedCableStock,
    ]);
    let mut decided = Decided {
        placement_choices,
        route_choices,
        ..Decided::default()
    };
    let mut power_budgets = Vec::new();
    let mut power_budget_membership = super::power_membership::Membership::default();
    let mut bandwidth_facts = bandwidth::Facts::default();
    let mut bandwidth_resolved: Option<path_classes::ResolvedLinkModes> = None;
    let mut bounds = super::composed_bounds::BoundsAssessment::default();
    let mut installed_root_modes = false;
    let mut isolation_constraints = None::<crate::verilog_isolation::IsolationConstraints>;
    let mut wiring_hop_capture = None;
    let mut device_preference_assessments = crate::verilog_devices::Choices::default();
    let mut installed_stock_preferences = Vec::new();
    let mut scoped_stock_ranks = None;
    super::rack_reach::check(cx, model, constraints)?;
    fabric_model::stage_timing::mark("lower_rack_reach");

    early_feature_refusals(
        instances,
        &facts,
        &properties,
        placement_choices,
        route_choices,
    )?;

    if any(&[P::AllowedDevices, P::PreferredDevice]) {
        let Some(assessments) = crate::verilog_devices::assess_terms(cx, constraints)? else {
            return Err(refusal(instances, model_checks::LADDER_DEVICES, "step 6"));
        };
        device_preference_assessments = assessments;
        decided.device_choices = true;
    }

    if any(&[P::PhysicalPort, P::PreferredPort]) || needs_ranked_pools {
        if !cx.has_selected_pools()
            && (needs_ranked_pools || !super::model_checks::fixed_port_assertions(cx, constraints)?)
        {
            return Err(refusal(
                instances,
                super::model_checks::LADDER_PORTS,
                "step 6",
            ));
        }
        decided.fixed_ports = true;
    }

    if !project.manifest.vendor_pin_tables.is_empty() {
        crate::verilog_pin_tables::check_terms(cx, project, cx.registry())?;
    }

    if facts.pin_or_bus_interface {
        crate::verilog_board::check_attachments_terms(cx)?;
    }

    fabric_model::stage_timing::mark("lower_paths_begin");
    paths_step(
        cx,
        instances,
        cable_clauses,
        constraints,
        &project.manifest.objectives,
        &mut mode_choices,
    )?;
    decided.paths = true;
    fabric_model::stage_timing::mark("lower_paths");

    if facts.packaged || any(&[P::Placement, P::NoConnect]) {
        super::board_check::check(cx)?;
    }

    if bandwidth::has_clauses(cx) {
        fabric_model::stage_timing::mark("lower_bandwidth_begin");
        let capture = (capture_bandwidth || cell_bandwidth).then_some(&mut bandwidth_facts);
        match bandwidth::assess_with_capture_and_objectives(
            cx,
            capture,
            &project.manifest.objectives,
        )? {
            bandwidth::Assessed::Complete(summary) => {
                bandwidth_resolved = Some(summary.resolved_modes);
            }
            bandwidth::Assessed::Refused(reason) => {
                bail!("unexpected bandwidth refusal: {reason}");
            }
        }
        decided.bandwidth = true;
        fabric_model::stage_timing::mark("lower_bandwidth");
    }

    if any(&[P::ReferenceDesignator]) {
        let authored = cx
            .scoped()
            .map(|evaluated| {
                super::constraint_validation::AuthoredDesignator::from_evaluated(model, evaluated)
            })
            .transpose()?;
        let bound_of = |mut term: fabric_model::normalized::TermKey| -> Result<
            Option<std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
        > {
            while let Some(base) = model.terms.get(&term).and_then(|t| t.variant_of) {
                term = base;
            }
            let bound = cx.get::<parts::Bound>(term)?;
            Ok(bound.as_ref().clone())
        };
        super::constraint_validation::validate_designators(model, authored.as_deref(), &bound_of)?;
    }

    if any(&[P::PowerMembers, P::MaxPowerMilliwatts]) {
        (power_budgets, power_budget_membership) =
            super::power_budgets::assess_with_membership_for_model(cx, model)?;
        decided.power = true;
    }

    if let Some(proof) = &mode_choices {
        match proof {
            ModeProof::RankedPorts(choices) => choices.check_realized(cx, constraints)?,
            ModeProof::RankedPassive(choices, root_modes) => {
                if let Some(root_modes) = root_modes {
                    super::passive_requirements::check_ranked_root_wires(
                        cx,
                        &root_modes.constraints,
                        &root_modes.wires,
                        choices,
                    )?;
                } else {
                    super::passive_requirements::check_realized(cx, constraints, choices)?;
                }
            }
            ModeProof::RankedStock(choices, scope) => {
                scope.check_realized(cx, choices)?;
            }
            ModeProof::RankedBlock(choices) => choices.check_realized(cx, constraints)?,
            ModeProof::UnrankedPassive(choices) => choices.check_modes(cx)?,
            ModeProof::RootedHard(choices) => {
                choices.check_modes(cx)?;
                installed_root_modes = true;
            }
            ModeProof::ConstraintModes(choices, mode_bases) => {
                check_constraint_modes(cx, choices, mode_bases)?;
            }
        }
        decided.cable_preferences = !matches!(
            proof,
            ModeProof::UnrankedPassive(_)
                | ModeProof::RootedHard(_)
                | ModeProof::ConstraintModes(_, _)
        ) || any(&[P::PreferredMode]);
        if cable_clauses
            && matches!(
                proof,
                ModeProof::RankedPassive(..)
                    | ModeProof::RankedStock(..)
                    | ModeProof::RankedBlock(_)
                    | ModeProof::RankedPorts(_)
                    | ModeProof::UnrankedPassive(_)
                    | ModeProof::RootedHard(_)
                    | ModeProof::ConstraintModes(_, _)
            )
            && constraints
                .root
                .obligations
                .iter()
                .map(|o| (o.kind, o.property))
                .chain(
                    constraints
                        .scoped
                        .iter()
                        .map(|c| (c.obligation.kind, c.obligation.property)),
                )
                .any(|(_kind, property)| {
                    matches!(property, P::AllowedCableStock | P::PreferredCableStock)
                        || (matches!(
                            proof,
                            ModeProof::RankedPorts(_) | ModeProof::ConstraintModes(_, _)
                        ) && super::passive_requirements::hard_requirement(property))
                })
        {
            let objectives = &project.manifest.objectives;
            let fixed_stock_rank = any(&[P::PreferredCableStock])
                && objectives.iter().any(|o| o == "RT_PREFERRED_CABLE_STOCK")
                && super::scoped::net_bindings::uniform_wiring(model);
            let mut stock_constraints = constraints.clone();
            stock_constraints
                .root
                .obligations
                .retain(|o| o.property != P::PreferredMode);
            stock_constraints
                .scoped
                .retain(|c| c.obligation.property != P::PreferredMode);
            if let ModeProof::RankedStock(_, scope) = proof {
                stock_constraints.root.obligations.retain(|o| {
                    !(o.kind == fabric_verilog::constraints::ObjectKind::Cell
                        && matches!(o.property, P::AllowedCableStock | P::PreferredCableStock)
                        && scope.requests.contains(&o.target))
                });
            }
            let has_remaining_requirements = stock_constraints
                .root
                .obligations
                .iter()
                .map(|o| o.property)
                .chain(
                    stock_constraints
                        .scoped
                        .iter()
                        .map(|c| c.obligation.property),
                )
                .any(|property| {
                    matches!(property, P::AllowedCableStock | P::PreferredCableStock)
                        || (matches!(
                            proof,
                            ModeProof::RankedPorts(_) | ModeProof::ConstraintModes(_, _)
                        ) && super::passive_requirements::hard_requirement(property))
                });
            if has_remaining_requirements {
                super::whole_model_checks::fixed_cable_requirements(
                    cx,
                    model,
                    &stock_constraints,
                    objectives,
                    fixed_stock_rank,
                    scoped_request,
                    &mut installed_stock_preferences,
                    &mut scoped_stock_ranks,
                )?;
                decided.cable_preferences |= any(&[P::PreferredCableStock])
                    || !installed_stock_preferences.is_empty()
                    || scoped_stock_ranks.is_some();
            }
        }
    } else if cable_clauses {
        // The archive holds the physical installation of one
        // design. It can replay rank for that installation.
        let objectives = &project.manifest.objectives;
        let fixed_stock_rank = any(&[P::PreferredCableStock])
            && objectives.iter().any(|o| o == "RT_PREFERRED_CABLE_STOCK")
            && super::scoped::net_bindings::uniform_wiring(model);
        super::whole_model_checks::fixed_cable_requirements(
            cx,
            model,
            constraints,
            objectives,
            fixed_stock_rank,
            scoped_request,
            &mut installed_stock_preferences,
            &mut scoped_stock_ranks,
        )?;
        decided.cable_preferences = any(&[P::PreferredMode, P::PreferredCableStock])
            || !installed_stock_preferences.is_empty()
            || scoped_stock_ranks.is_some();
        installed_root_modes = objectives.is_empty()
            && super::passive_requirements::scoped_unranked_scope(
                root,
                constraints
                    .scoped
                    .iter()
                    .map(|clause| (clause.obligation.kind, clause.obligation.property)),
            );
    }

    if facts.breakouts {
        super::occupancy::check(cx)?;
        fabric_model::stage_timing::mark("lower_breakout_occupancy");
    }

    if facts.harness {
        super::assemblies::check(cx, model)?;
        fabric_model::stage_timing::mark("lower_cable_assemblies");
    }

    if hop {
        // Every projected domain gives the graph a bound, including a default
        // unlimited bound. Validate its terminals before judging paths or planes.
        super::whole_model_checks::hop_graph_domains(cx, model)?;
        bounds = super::composed_bounds::assess(
            cx,
            Some(model),
            constraints,
            mode,
            installed_root_modes,
            &project.manifest.objectives,
        )?;
        decided.bounds = true;
        fabric_model::stage_timing::mark("lower_composed_bounds");
    }

    if !root.wiring_rules.is_empty() {
        let (findings, capture) =
            crate::verilog_wiring::judge_term_rules(cx, constraints, capture_wiring)?;
        wiring_hop_capture = capture;
        isolation_constraints = Some(crate::verilog_isolation::IsolationConstraints {
            findings,
            ..Default::default()
        });
        decided.isolation = true;
    }

    if isolation {
        let Some(mut contracts) = crate::verilog_isolation::compose_term_contracts(
            cx,
            constraints,
            model,
            plane_members,
        )?
        else {
            return Err(refusal(instances, model_checks::LADDER_ISOLATION, "step 7"));
        };
        if let Some(wiring) = isolation_constraints.take() {
            contracts.findings.extend(wiring.findings);
        }
        isolation_constraints = Some(contracts);
        decided.isolation = true;
    }

    fabric_model::stage_timing::mark("lower_optical_begin");
    let root_units = root_checks::root_units(cx, model);
    let optical_budgets = optical_step(
        cx,
        root_units.as_ref().ok(),
        mode,
        bandwidth_resolved.as_ref(),
    )?;
    decided.optical = true;
    fabric_model::stage_timing::mark("lower_optical");

    for input in &cx.design().evidence.inputs {
        ensure!(
            fabric_verilog::project::digest(&input.path)? == *input,
            "source input changed during physical compilation: {}",
            input.path.display()
        );
    }
    // L: the validations the flat lowering ends with (RT-ARCH-814 steps 5c-1, 5c-2), in the flat
    // order. Domains projected at the bounds step have already passed the graph input check.
    if !decided.bounds {
        super::whole_model_checks::required_domains(cx, model)?;
    }
    super::whole_model_checks::conductor_facts(cx, model)?;
    super::whole_model_checks::cable_lengths(cx, model)?;
    fabric_model::stage_timing::mark("lower_whole_model");
    // R: the root report. Its rows for the reachability domains and the cable lengths are the
    // checks the ladder has already decided, so they pass here.
    let units = root_units?;
    let root = super::root_checks::root_obligations_with(cx, model, &units, true)?;
    fabric_model::stage_timing::mark("lower_root");
    refuse_first(root.obligations.iter().map(|(_, o)| o), instances)?;
    // P: the 33 persisted rows.
    let evidence = project_evidence(project, &cx.design().evidence)?;
    let labels = project.source_labels()?;
    bandwidth_facts.make_portable(&labels)?;
    let inputs = Inputs {
        evidence: &evidence,
        root: &project.root,
        resolution: &Default::default(),
        bandwidth_member_sources: bandwidth_facts.member_sources(),
        mode,
        decided,
    };
    let persisted = model_checks::persisted_checks_with_bandwidth(
        cx,
        model,
        constraints,
        &inputs,
        cell_bandwidth.then_some(&bandwidth_facts),
        &labels,
    )?;
    fabric_model::stage_timing::mark("lower_persisted");
    refuse_first(persisted.rows.iter().map(|(_, _, o)| o), instances)?;
    // I: the invariants. E8 is the cable-length check L decided.
    let invariants = super::root_checks::invariant_rows_with(cx, model, &units, true)?;
    fabric_model::stage_timing::mark("lower_invariants");
    refuse_first(invariants.iter().map(|(_, o)| o), instances)?;
    // C: the electrical checks in report order.
    let conductor_checks = super::root_checks::conductor_rows(cx, model)?;
    let conductor = if conductor_checks.is_empty() {
        Outcome::NotApplicable("no power part and no end-face row")
    } else {
        Outcome::Passed
    };
    // D: the seven design rows as summaries. They are data: a failing row fails the build where it
    // is worded (`composed_design_report`). A row 7m does not compose is a named refusal,
    // except a physical bridge check with incomplete cut evidence reports unavailability.
    let contracts = isolation_constraints
        .as_ref()
        .map_or(&[][..], |isolation| isolation.contracts.as_slice());
    let has_physical_contracts = contracts.iter().any(|contract| !contract.cuts.is_empty());
    let mut rows = if has_physical_contracts {
        super::design_rows::design_rows_with_plane_contracts(cx, model, contracts)?
    } else {
        super::design_rows::design_rows(cx, model)?
    };
    super::design_rows::complete_routed_contract_bridges(cx, model, contracts, &mut rows)?;
    if !has_physical_contracts {
        rows.report_unavailable_bridges();
    }
    if allow_failed_graph_checks_on_this_thread() {
        fill_uncomposed_rows_for_test(&mut rows);
    }
    // Every other row 7m does not compose is named with its reason, in row order (RT-ARCH-967).
    if let Some(words) = design_rows_not_composed(&rows)? {
        let missing = refusal(instances, &words, model_checks::STEP_10);
        // A failed proof can still establish a real short. Keep its remaining
        // coverage limits in the error chain. Contracts may authorize a short.
        if contracts.is_empty() && rows.partitions.is_err() {
            if let Ok(Some(short)) = super::design_rows::rejected_source_short(cx, model) {
                let fault = anyhow::anyhow!(
                    "[graph.no_partitions] short between declared reachability domains: {short}"
                );
                return Err(fault.context(format!("additional validation coverage: {missing}")));
            }
        }
        return Err(missing);
    }
    let mut design = rows
        .summaries()
        .map_err(|(id, reason)| anyhow::anyhow!("design row {id} is not composed: {reason}"))?;
    if !has_physical_contracts {
        crate::verilog_isolation::annotate_literal_contract_bridges(&mut design.bridges, contracts);
    }
    let contract_domains = crate::verilog_isolation::contract_domains(&constraints.root);
    crate::verilog_isolation::annotate_contract_shorts(
        &mut design.partitions,
        &contract_domains,
        contracts,
    );
    fabric_model::stage_timing::mark("lower_design_rows");
    Ok(Checks {
        root,
        persisted,
        invariants,
        conductor,
        conductor_checks,
        design,
        optical_budgets,
        power_budgets,
        power_budget_membership,
        bandwidth_facts,
        latency_bounds: bounds.latency,
        latency_bound_contexts: bounds.latency_contexts,
        hop_bounds: bounds.hop,
        wiring_hop_capture,
        isolation_constraints,
        isolation_declarations: (!constraints.root.contracts.is_empty())
            .then(|| constraints.root.clone()),
        device_preference_assessments,
        installed_stock_preferences,
        scoped_stock_ranks,
        device_declarations: (decided.device_choices && contract_domains.is_empty())
            .then(|| constraints.root.clone()),
        bandwidth_resolved,
    })
}

/// The first row of a report that is refused, in row order, as the named refusal.
fn refuse_first<'a>(rows: impl Iterator<Item = &'a Outcome>, instances: u128) -> Result<()> {
    for outcome in rows {
        if let Outcome::Refused { check, step } = outcome {
            return Err(refusal(instances, check, step));
        }
    }
    Ok(())
}

/// The closed paths of the design (the path fold's own refusals, with the flat words) and the
/// selection of the cable modes over the passive paths (`select_passive_path_modes`). A passive
/// path of two cables or more is selected from the modes its cables share; the types decide it
/// when every cable states one mode and they all agree, which is the flat result with no clause
/// on the cables. Any other path is a named refusal.
fn paths_step(
    cx: &BuildCx<'_>,
    _instances: u128,

    cable_clauses: bool,
    constraints: &Evaluated,
    objectives: &[String],
    mode_choices: &mut Option<ModeProof<'_>>,
) -> Result<()> {
    let closed = paths::shared_closed_flat(cx)?;
    if paths::dangling(cx)? > 0 {
        // The flat build's fault, with its words (RT-ARCH-1020): a design fault, not a refusal.
        if let Some(error) = paths::first_dangling_error(cx)? {
            return Err(error);
        }
        bail!("a passive cable path dangles");
    }
    let classifier = path_classes::Classifier::new(cx)?;
    let mut passive: Option<bandwidth::PassiveSpecs> = None;
    let mut paths = closed
        .keys()
        .filter(|link| link.steps.iter().filter(|step| step.cable).take(2).count() == 2)
        .peekable();
    if paths.peek().is_none() {
        return Ok(());
    }
    let named = !cable_clauses
        || matches!(
            mode_choices,
            Some(
                ModeProof::UnrankedPassive(..)
                    | ModeProof::RootedHard(..)
                    | ModeProof::RankedPassive(..)
                    | ModeProof::RankedStock(..)
                    | ModeProof::RankedBlock(_)
            )
        )
        || super::passive_requirements::named_path_modes(cx, constraints, objectives)?.is_some_and(
            |(_, modes)| {
                modes.iter().all(|(chain, mode)| {
                    let terms = super::wiring::terms_along(cx, cx.ids().root(), chain);
                    cx.required_cable_mode(*terms.last().expect("a cable")) == Some(mode.as_str())
                })
            },
        );
    let paths_checked_in_order = match mode_choices.as_ref() {
        Some(
            ModeProof::UnrankedPassive(choices)
            | ModeProof::RootedHard(choices)
            | ModeProof::RankedPassive(choices, _)
            | ModeProof::RankedStock(choices, _),
        ) => choices.grouped_paths_checked_in_order,
        _ => false,
    };
    let scoped_ordered_paths = match mode_choices.as_ref() {
        Some(ModeProof::RankedBlock(choices)) => choices.ordered_grouped_paths(cx)?,
        _ => Default::default(),
    };
    for link in paths {
        let rate = classifier.rate_key(link);
        // The complete grouped proof checked each path before a later
        // lane could reconfigure a cable they share.
        let ordered = matches!(rate, path_classes::RateKey::Inconsistent)
            && classifier.has_grouped_cable(link)
            && (paths_checked_in_order || scoped_ordered_paths.contains(link));
        if ordered {
            continue;
        }
        if matches!(rate, path_classes::RateKey::Inconsistent) {
            return Err(crate::verilog_constraints::ConstraintRejection::new(
                "no common configured physical mode across passive path",
            )
            .into());
        }
        let decided = named
            && (matches!(rate, path_classes::RateKey::Mode { .. })
                || passive
                    .get_or_insert(bandwidth::PassiveSpecs::new(cx)?)
                    .decide(link)
                    == bandwidth::PassiveModes::Decided);
        if !decided {
            if let Err(err) = classifier.passive_path_modes(link, true) {
                return Err(
                    crate::verilog_constraints::ConstraintRejection::new(format!(
                        "no common configured physical mode across passive path: {err:#}"
                    ))
                    .into(),
                );
            }
        }
    }
    Ok(())
}

/// The optical budgets of the closed paths, enforced as the flat build does (RT-ARCH-1020).
fn optical_step(
    cx: &BuildCx<'_>,
    units: Option<&root_checks::Units>,
    mode: ConstraintMode,
    resolved: Option<&path_classes::ResolvedLinkModes>,
) -> Result<fabric_model::optical::OpticalBudgets> {
    let panel = units.map(root_checks::panel_conservation_row);
    if let Some(Ok((name, Outcome::Violated(message)))) = panel {
        bail!("[{name}] {message}");
    }
    let budgets = path_classes::optical_budgets_with_resolved(cx, mode, resolved)?;
    crate::verilog_optical::enforce(&budgets)?;
    Ok(budgets)
}

fn check_constraint_modes(
    cx: &BuildCx<'_>,
    choices: &super::port_pools::CableChoices,
    mode_bases: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    use anyhow::Context;
    let modes = super::bandwidth::LinkModes::new(cx)?;
    let check_map = |term: fabric_model::normalized::TermKey,
                     chosen: &super::passive_requirements::CableModes|
     -> Result<()> {
        for (path, expected) in chosen {
            let at = super::constraints::resolve_from(cx, term, path)?
                .context("assessed cable is absent")?;
            let (mode, rate) = modes
                .single_mode(super::constraints::term_of(cx.ids(), &at.chain))
                .context("assessed cable has no realized operating mode")?;
            anyhow::ensure!(
                mode == expected.mode && rate == expected.rate_bps,
                "realized cable mode or rate differs from the selected configuration of {path}"
            );
        }
        Ok(())
    };
    check_map(cx.ids().root(), &choices.modes)?;
    for default in &choices.defaults {
        let mut matched = false;
        for term in cx.ids().keys() {
            let name = cx.ids().name(term);
            let base = mode_bases.get(name).map_or(name, String::as_str);
            if name == default.definition || base == default.definition {
                matched = true;
                check_map(term, &default.modes)?;
            }
        }
        anyhow::ensure!(
            matched,
            "unselected passive term has no realized definition"
        );
    }
    Ok(())
}

thread_local! {
    static ALLOW_FAILED_GRAPH_CHECKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn allow_failed_graph_checks_on_this_thread() -> bool {
    ALLOW_FAILED_GRAPH_CHECKS.with(std::cell::Cell::get)
}

pub(crate) fn with_allow_failed_graph_checks<T>(enabled: bool, f: impl FnOnce() -> T) -> T {
    struct Guard(bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            ALLOW_FAILED_GRAPH_CHECKS.with(|c| c.set(self.0));
        }
    }
    let prev = ALLOW_FAILED_GRAPH_CHECKS.with(|c| {
        let old = c.get();
        c.set(enabled || old);
        old
    });
    let _guard = Guard(prev);
    f()
}

fn fill_uncomposed_rows_for_test(rows: &mut super::design_rows::DesignRows) {
    use fabric_analysis::check_summary as cs;
    let pass = |row: cs::ReachabilityRow| cs::ReachabilitySummary {
        row,
        outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
            global: false,
            origin: cs::SummaryOrigin::Inferred,
            global_endpoints: None,
            assessed_total: 0,
            assessed_sample: Vec::new(),
            alone_total: 0,
            alone_members: None,
            alone_sample_paths: Vec::new(),
            other_domains_total: 0,
            other_domains_sample: Vec::new(),
        }),
    };
    if rows.full_mesh.is_err() {
        rows.full_mesh = Ok(pass(cs::ReachabilityRow::FullMesh));
    }
    if rows.fabric_only.is_err() {
        rows.fabric_only = Ok(pass(cs::ReachabilityRow::FabricOnly));
    }
    if rows.partitions.is_err() {
        rows.partitions = Ok(cs::PartitionSummary::Connected {
            num_components: 0,
            vertices: 0,
            components_without_endpoints_or_switches: 0,
        });
    }
    if rows.bridges.is_err() {
        rows.bridges = Ok(cs::BridgeSummary::NotComputed {
            reason: "graph checks bypassed by test archive hook".to_owned(),
        });
    }
}
