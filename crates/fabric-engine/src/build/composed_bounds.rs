//! The reachability domains, hop bounds and latency bounds of a design over the expansion budget
//! (RT-ARCH-814 step 4b.6-1f), decided by the composed facts with the flat words.
//!
//! The flat lowering projects the domains (`verilog_hops::plan`), checks each bound's hop count and
//! then assesses the latency bounds (`verilog_latency::assess`), in that order, and in strict mode
//! rejects the first domain over a bound. Over the budget there is no flat model, so the same
//! decisions come from [`Domains`] (whose refusals are `project`'s, in its words, and which the
//! term lowering has already run), [`hop_bound::assess`] and [`LatencyFold`]:
//!
//! * a hop bound that fails is the flat rejection, the same words and blamed clauses;
//! * a domain the skeleton does not model, or the fold does not certify, would need the flat check
//!   over the expanded model; over the budget that is a named refusal, never a skip;
//! * in strict mode a certified domain over a bound, or with a spread over its bound, is the flat
//!   rejection through the one function [`strict_rejection`]; in warn mode the flat build records
//!   the finding as a warning, and so does this: the [`LatencyBounds`] of the domains (the
//!   findings are their `messages`) are returned for the model to hold, never refused
//!   (RT-ARCH-1007).
//!
//! The function returns `Ok` when every bound holds or is recorded: the entry "the reachability
//! domains, hop bounds and latency bounds" of [`super::uncomposed`] is then complete.
use super::constraints::Whole;
use super::domain_reps::RepClaims;
use super::domains::BoundContext;
use super::hop_bound;
use super::latency_fold::{forced_fallback, require_composed_domains, LatencyFold};
use super::BuildCx;
use crate::verilog_hops::Bound;
use anyhow::Result;
use fabric_model::latency::LatencyBounds;
use fabric_model::optical::ConstraintMode;
use fabric_verilog::constraints::Evaluated;

/// Decide the domains, the hop bounds and the latency bounds. `Ok(())` when each holds (or the
/// design has none); an error is the flat rejection or a named refusal.
///
/// `model` is the lowered model. Within the expansion budget a design whose shape the skeleton does
/// not model has its hop bounds checked on the expansion of `model` (the flat check itself), so a
/// caller that has the model passes it; without one such a design is an error naming the reason.
pub fn decide(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
    constraints: &Evaluated,
    mode: ConstraintMode,
) -> Result<()> {
    latency_bounds(cx, model, constraints, mode).map(|_| ())
}

/// [`decide`], with the latency bounds it assessed, the folded domains in the order of the
/// bounds: the record the flat build holds in its `LatencyBounds` (`None` when no domain is
/// assessed for latency). A finding that does not hold is the flat rejection in strict mode and a
/// recorded finding in warn mode.
pub fn latency_bounds(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
    constraints: &Evaluated,
    mode: ConstraintMode,
) -> Result<Option<LatencyBounds>> {
    // Callers can supply the source terms before the producer specializes
    // an explicitly selected cable. A grouped block declaration may then
    // span several effective operating types. Split the source terms first
    // so the claims retain the appropriate representative for each figure.
    if !forced_fallback()
        && cx.cable_modes.is_none()
        && !constraints.scoped_domains.is_empty()
        && cx.selected_pools.is_none()
        && cx.placement_choices().is_empty()
        && model.is_none_or(|model| {
            model.variant_contexts.is_empty()
                && model.placement_overrides.is_empty()
                && model.context_overrides.is_empty()
        })
        && super::passive_requirements::scoped_unranked_scope(
            &constraints.root,
            constraints
                .scoped
                .iter()
                .map(|c| (c.obligation.kind, c.obligation.property)),
        )
    {
        let mut modes = std::collections::BTreeMap::new();
        let defaults =
            super::passive_requirements::scoped_unranked_source_choices(cx, &constraints.root)?;
        let (specialized, _) = super::specialize::specialize(
            cx.design(),
            constraints,
            cx.registry(),
            super::specialize::StockPolicy::Singleton,
            true,
            Some(&mut modes),
            defaults.as_ref(),
        )?;
        let original_facts = if let Some(model) = model {
            let source = super::term_lower(cx)?;
            source.terms == model.terms && source.cells == model.cells && source.rows == model.rows
        } else {
            true
        };
        if let Some((design, evaluated)) = specialized.filter(|_| original_facts) {
            let specialized = BuildCx::for_compilation(&design, cx.registry())?
                .with_scoped(&evaluated)
                .with_cable_modes(&modes);
            return Ok(assess(&specialized, None, &evaluated, mode, false, &[])?.latency);
        }
    }
    Ok(assess(cx, model, constraints, mode, false, &[])?.latency)
}

#[derive(Default)]
pub(crate) struct BoundsAssessment {
    pub hop: hop_bound::HopFacts,
    pub latency: Option<LatencyBounds>,
    pub latency_contexts: Vec<BoundContext>,
}

pub(crate) fn assess(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
    constraints: &Evaluated,
    mode: ConstraintMode,
    installed_root_modes: bool,
    objectives: &[String],
) -> Result<BoundsAssessment> {
    if !forced_fallback() {
        if let Some(model) = model {
            super::domain_reps::prepare_routed_groups(cx, model, installed_root_modes, objectives);
        }
    }
    let set = cx.get::<RepClaims>(Whole)?;
    if set.bounds.is_empty() {
        return Ok(BoundsAssessment::default());
    }
    let hop = match hop_bound::assess(cx, model)? {
        Ok(hop) => hop,
        Err(rejection) => {
            return Err(set
                .bound_rejection(
                    cx,
                    constraints,
                    rejection.bound,
                    rejection.words,
                    rejection.clauses,
                )?
                .into());
        }
    };
    let fold = cx.get::<LatencyFold>(Whole)?;
    if fold.domains.is_empty() {
        return Ok(BoundsAssessment {
            hop,
            ..Default::default()
        });
    }
    let mut physical = match model {
        Some(model)
            if !forced_fallback()
                && (fold.fallback() != 0
                    || super::terminal_ends::switch_topology_varies(model)) =>
        {
            super::reported_paths::physical_domain::assess(
                cx,
                model,
                &set,
                &fold.domains,
                objectives,
            )?
        }
        _ => Default::default(),
    };
    // Some callers hold the original term wiring before a model has been published.
    // Reuse the term lowerer's routes, spans and internal incidences for a placed
    // proof when the type-only fold lacks a signature.
    let derived;
    let model = if model.is_none() && fold.fallback() != 0 && !forced_fallback() {
        derived = super::term_lower(cx)?;
        Some(&derived)
    } else {
        model
    };
    if let Some(model) = model.filter(|_| !forced_fallback()) {
        super::reported_paths::physical_domain::complete_from_terms(
            cx,
            model,
            &set,
            &fold.domains,
            objectives,
            &mut physical,
        )?;
    }
    require_composed_domains(
        &fold,
        |index| physical.reports.contains_key(&index),
        |index| physical.required.contains(&index),
    )?;
    let strict = mode == ConstraintMode::Strict;
    let mut recorded = LatencyBounds::none(mode);
    let mut latency_contexts = Vec::with_capacity(fold.domains.len());
    for domain in &fold.domains {
        let Some(result) = physical
            .reports
            .remove(&domain.bound)
            .or_else(|| domain.domain.clone())
        else {
            // Every domain missing a structural or physical result was refused above.
            if !strict {
                continue;
            }
            return Err(super::uncomposed::Uncomposed::new(format!(
                "the latency bound of domain {} is decided by the flat check within the expansion budget",
                domain.scope
            ))
            .into());
        };
        if strict {
            let b = &set.bounds[domain.bound];
            let bound =
                Bound::from_parts(b.scope.clone(), b.max, b.origins.clone(), b.clauses.clone());
            if let Some((words, clauses)) =
                crate::verilog_latency::strict_rejection(&result, &bound)
            {
                return Err(set
                    .bound_rejection(cx, constraints, domain.bound, words, clauses)?
                    .into());
            }
        }
        // Warn mode records the finding: it is in the domain's state and spreads, and the
        // bounds' `messages` word it.
        recorded.domains.push(result);
        latency_contexts.push(set.bound_contexts[domain.bound].clone());
    }
    Ok(BoundsAssessment {
        hop,
        latency: Some(recorded),
        latency_contexts,
    })
}
