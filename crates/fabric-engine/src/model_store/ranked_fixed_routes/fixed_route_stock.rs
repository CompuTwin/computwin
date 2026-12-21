//! Independently check stock against each authenticated authored route candidate.

use crate::build::{
    fixed_routes_terms::stock, passive_requirements::stock_modes, routes::ModelSource,
};
use crate::model_store::{verify_non_selected_candidates, RejectionProofs};
use crate::verilog_constraints::ConstraintRejection;
use crate::verilog_link_requests::{candidate_count, stock_picks};
use anyhow::{ensure, Context, Result};
use std::{collections::BTreeMap, sync::Arc};

pub(super) fn bound_alternatives(
    bindings: &crate::model_store::TermBindings,
    slots: &[crate::verilog_link_requests::Slot<'_>],
    refs: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<BTreeMap<String, stock_modes::StockBindings>> {
    let alternatives = refs
        .iter()
        .map(|(target, bindings_by_stock)| {
            let choices = bindings_by_stock
                .iter()
                .map(|(id, binding)| {
                    Ok((
                        id.clone(),
                        Arc::new(crate::verilog_persistence::bound_from_tables(
                            &bindings.specifications,
                            &bindings.bindings,
                            binding,
                        )?),
                    ))
                })
                .collect::<Result<BTreeMap<_, _>>>()?;
            Ok((target.clone(), choices))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    ensure!(
        stock::equivalent(&alternatives)?
            && stock_modes::retain_alternatives(&alternatives, &mut Default::default())?
                .by_request(slots)?
                == *refs,
        "fixed-route stock alternative bindings differ from their physical identity"
    );

    Ok(alternatives)
}

/// Re-evaluate each stock candidate on its normalized route, including optical
/// feasibility and the reason for each rejection.
#[allow(clippy::too_many_arguments)]
pub(super) fn replay_candidates(
    stored: &crate::model_store::StoredModel,
    constraints: &fabric_verilog::constraints::ConstraintSet,
    saved: &crate::model_store::resolution_ranks::SavedResolution,
    slots: &[crate::verilog_link_requests::Slot<'_>],
    selected: &[String],
    alternatives: &BTreeMap<String, stock_modes::StockBindings>,
    mut physical: fabric_model::FabricDef,
    proofs: &mut RejectionProofs,
) -> Result<()> {
    let model = &stored.model;
    let resolution = saved.evidence();
    let required = stock::has_required_route(constraints);
    let mut resolver = crate::model_store::ModelResolver::new(model);
    let bound = |term| super::installation::bound(model, &stored.bindings, term);
    let source = ModelSource::new(model, model);
    let mut cable_slots = BTreeMap::new();
    ensure!(
        selected.len() == slots.len(),
        "fixed-route stock selection has incomplete slots"
    );
    let mut lengths = Vec::with_capacity(slots.len());
    let mut cable_ends = Vec::with_capacity(slots.len());
    for (index, slot) in slots.iter().enumerate() {
        let at = resolver.resolve_instance(&slot.target)?;
        let chain: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
        ensure!(
            cable_slots.insert(chain, index).is_none(),
            "fixed-route stock requests share a cable placement"
        );
        let chosen = &selected[index];
        let bound = bound(at.term)?;
        let choices = &alternatives[&slot.target];
        ensure!(
            choices[chosen].as_ref() == &bound,
            "fixed-route stock winner differs from its realized binding"
        );
        if choices.len() == 1 {
            lengths.push(BTreeMap::new());
            cable_ends.push(None);
            continue;
        }
        let mut ends = physical
            .connectors
            .iter()
            .enumerate()
            .filter(|(_, end)| end.authored_cable_id.as_deref() == Some(&slot.target));
        let (Some((first, _)), Some((last, _)), None) = (ends.next(), ends.next(), ends.next())
        else {
            anyhow::bail!("fixed-route stock request must name a single physical cable");
        };
        cable_ends.push(Some([first, last]));
        lengths.push(
            choices
                .iter()
                .map(|(id, cable)| {
                    let length = crate::verilog_cable_rows::cable_length(&slot.target, cable)?
                        .0
                        .context("fixed-route stock alternative lacks an exact length")?;
                    Ok((id.as_str(), length.meters()))
                })
                .collect::<Result<BTreeMap<_, _>>>()?,
        );
    }

    let optical = stored.optical_budgets()?;
    ensure!(
        optical.constraints == fabric_model::optical::ConstraintMode::Strict,
        "fixed-route stock search lacks the strict optical policy"
    );
    let scope = stock_modes::Scope {
        requests: slots.iter().map(|slot| slot.target.clone()).collect(),
        modes: crate::verilog_constraints::uninvoked(),
        owners: BTreeMap::new(),
        has_root_net_sets: false,
        selector_cables: Default::default(),
    };
    let mut bounds = BTreeMap::new();
    let mut seeds: std::collections::BTreeSet<_> = cable_slots.keys().cloned().collect();
    for route in &physical.cable_route_assignments {
        let cable = resolver.resolve_instance(&route.cable_id)?;
        seeds.insert(cable.chain.iter().map(|&(_, cell)| cell).collect());
    }
    let routes = stock_modes::complete_routes(
        &source,
        seeds,
        &scope,
        BTreeMap::new(),
        |term| model.placement_counts.get(&term).copied(),
        |term| {
            if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(term) {
                entry.insert(Arc::new(bound(term)?));
            }
            Ok(Some(bounds[&term].specification.terminals.len()))
        },
        |_, _| Ok(None),
    )?
    .context("fixed-route stock search lacks complete passive routes")?;
    let entries: Vec<fabric_model::authored_connectors::AuthoredConnector> = model
        .root_facts
        .get("authored_connectors")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let catalog = fabric_model::authored_connectors::design_connector_catalog(&entries)
        .map_err(anyhow::Error::msg)?;

    let stocks = candidate_count(slots)?;
    let isolation = stored.producer.get("isolation_constraints");
    let accepts_isolation = isolation.is_some();
    let selected_isolation = isolation
        .and_then(|v| v["findings"].as_array())
        .map_or(0, Vec::len);
    let latency = stored.latency_bounds()?;
    let selected_warnings = crate::verilog_resolution::constraint_warnings_of(
        &optical,
        &latency
            .clone()
            .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(optical.constraints)),
    );
    let accepts_warnings = optical.constraints == fabric_model::optical::ConstraintMode::Warn;
    verify_non_selected_candidates(resolution, accepts_isolation, accepts_warnings)?;
    let selected_candidates: Vec<_> = resolution
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.parameters == resolution.selected)
        .collect();
    let optimum = saved.canonical_optimum();
    let may_reject_outside_stock_and_routes = resolution.objectives.iter().any(|o| {
        !matches!(
            o.as_str(),
            "RT_PREFERRED_CABLE_STOCK" | "RT_PREFERRED_ROUTE"
        )
    }) || selected_candidates
        .iter()
        .any(|(_, c)| !c.ports.is_empty() || !c.placements.is_empty());
    let has_outer_axes = required
        || selected_candidates
            .iter()
            .any(|(_, c)| !c.ports.is_empty() || !c.placements.is_empty() || !c.routes.is_empty());
    let require_complete_groups = !resolution.objectives.is_empty();
    let mut isolation_by_ports: BTreeMap<&[crate::verilog_constraints::PortChoice], usize> =
        BTreeMap::new();
    let mut warnings_by_context: BTreeMap<
        (
            &[crate::verilog_constraints::PortChoice],
            &[crate::verilog_route_choice::RouteChoice],
            usize,
        ),
        usize,
    > = BTreeMap::new();
    let mut current_outer: Option<(
        &[crate::verilog_constraints::PortChoice],
        &[crate::verilog_placement_choice::PlacementChoice],
        &[crate::verilog_route_choice::RouteChoice],
    )> = None;
    let mut stock_ordinal = 0usize;
    let mut group_had_feasible = false;
    let mut group_had_clean = false;
    let mut group_had_placements = false;
    let mut group_had_routes = false;
    for (ordinal, &(cand_index, candidate)) in selected_candidates.iter().enumerate() {
        let outer = (
            candidate.ports.as_slice(),
            candidate.placements.as_slice(),
            candidate.routes.as_slice(),
        );
        if current_outer.is_some_and(|prev| prev != outer) {
            if (group_had_feasible || group_had_placements || group_had_routes)
                && (require_complete_groups || !group_had_clean)
            {
                ensure!(
                    stock_ordinal == stocks,
                    "fixed-route stock resolution does not cover every authored stock"
                );
            } else if stock_ordinal < stocks
                && require_complete_groups
                && !group_had_feasible
                && !group_had_placements
                && !group_had_routes
            {
                if let Some(prev) = current_outer {
                    ensure!(
                        stock_ordinal == 1 && !prev.0.is_empty(),
                        "fixed-route stock resolution does not cover every authored stock"
                    );
                }
            }
            stock_ordinal = 0;
            group_had_feasible = false;
            group_had_clean = false;
            group_had_placements = false;
            group_had_routes = false;
        }
        current_outer = Some(outer);
        ensure!(
            stock_ordinal < stocks,
            "fixed-route stock resolution exceeds authored stock alternatives"
        );
        if !candidate.placements.is_empty() {
            group_had_placements = true;
        }
        if !candidate.routes.is_empty() {
            group_had_routes = true;
        }
        if candidate.feasible {
            group_had_feasible = true;
            if candidate.isolation_findings == 0 && candidate.constraint_warnings == 0 {
                group_had_clean = true;
            }
        }
        ensure!(
            (candidate.isolation_findings == 0 || (accepts_isolation && candidate.feasible))
                && (candidate.constraint_warnings == 0 || (accepts_warnings && candidate.feasible)),
            "fixed-route stock candidate {ordinal} carries invalid isolation or warning counts"
        );
        if !candidate.feasible && required && candidate.routes.is_empty() {
            ensure!(
                may_reject_outside_stock_and_routes
                    && candidate.objective_ranks.is_none()
                    && candidate.rejection.is_some()
                    && candidate.isolation_findings == 0
                    && candidate.constraint_warnings == 0,
                "fixed-route stock candidate {ordinal} rejection differs from the authored pathway and stock"
            );
            candidate
                .constraint_failure
                .as_ref()
                .context("fixed-route stock candidate lacked a typed failure")?
                .validate()?;
            if candidate.placements.is_empty() && !candidate.ports.is_empty() {
                ensure!(
                    stock_ordinal == 0,
                    "fixed-route stock candidate {ordinal} has unexpected post-port stocks"
                );
            } else if candidate.placements.is_empty() {
                anyhow::bail!("fixed-route stock candidate {ordinal} omits required route choices");
            }
            stock_ordinal += 1;
            continue;
        }
        let picks = stock_picks(slots, stock_ordinal)?;
        if required {
            for choice in &candidate.routes {
                let assigned = physical
                    .cable_route_assignments
                    .iter_mut()
                    .find(|route| route.cable_id == choice.target)
                    .context("stock route candidate lacks a normalized cable assignment")?;
                assigned.pathway_segments.clone_from(&choice.segments);
            }
        }
        for (index, ends) in cable_ends.iter().enumerate() {
            if let Some(ends) = ends {
                let length = Some(lengths[index][picks[index]]);
                for end in ends {
                    physical.connectors[*end].length_m = length;
                }
            }
        }
        let mut replayed_warnings = None;
        let mut is_mode_rejection = false;
        let mut is_route_rejection = false;
        let reject = match stock_modes::decide(
            &source,
            &scope,
            &routes,
            stock_modes::LengthProof::Varies,
            optical.constraints,
            &catalog,
            |_, _| Ok(None),
            |term, chain| {
                if let Some(&index) = cable_slots.get(chain) {
                    return Ok(Some(Arc::clone(
                        &alternatives[&slots[index].target][picks[index]],
                    )));
                }
                if let std::collections::btree_map::Entry::Vacant(entry) = bounds.entry(term) {
                    entry.insert(Arc::new(bound(term)?));
                }
                Ok(Some(Arc::clone(&bounds[&term])))
            },
        )?
        .context("fixed-route stock candidate lacks complete optical evidence")?
        {
            stock_modes::Decision::Rejected(_, error) => {
                is_mode_rejection = true;
                Some(error)
            }
            stock_modes::Decision::Incomplete(error) => return Err(error),
            stock_modes::Decision::Selected(_, Some(actual)) => {
                replayed_warnings = Some(crate::verilog_resolution::optical_warnings_of(
                    &actual.budgets,
                ));
                if picks
                    .iter()
                    .copied()
                    .eq(selected.iter().map(String::as_str))
                    && (!required || optimum.is_some_and(|winner| std::ptr::eq(winner, candidate)))
                {
                    ensure!(
                        optical == actual.budgets,
                        "fixed-route stock winner differs from the optical assessment"
                    );
                    actual.verify_geometry(model)?;
                }
                match crate::verilog_fixed_routes::assess_assigned_routes(constraints, &physical) {
                    Err(error) => {
                        is_route_rejection = true;
                        Some(error)
                    }
                    Ok(()) => crate::verilog_optical::enforce(&actual.budgets).err(),
                }
            }
            _ => {
                anyhow::bail!("fixed-route stock candidate lacks a physical assessment")
            }
        };
        if let Some(error) = reject {
            let typed = &error
                .downcast_ref::<ConstraintRejection>()
                .context("fixed-route stock rejection lacks a typed physical verdict")?
                .0;
            let explanation = format!("{error:#}");
            let evidence = (explanation.clone(), typed.clone());
            if is_mode_rejection {
                proofs.mode.insert(cand_index, evidence);
            } else if is_route_rejection {
                proofs.route.insert(cand_index, evidence);
            } else {
                proofs.optical.insert(cand_index, evidence);
            }
            if !is_mode_rejection
                && !candidate.feasible
                && may_reject_outside_stock_and_routes
                && (!candidate.placements.is_empty() || !candidate.ports.is_empty())
            {
                ensure!(
                    candidate.objective_ranks.is_none()
                        && candidate.rejection.is_some()
                        && candidate.isolation_findings == 0
                        && candidate.constraint_warnings == 0,
                    "fixed-route stock candidate {ordinal} carries invalid rejection metadata"
                );
                candidate
                    .constraint_failure
                    .as_ref()
                    .context("fixed-route stock candidate lacked a typed failure")?
                    .validate()?;
            } else if is_mode_rejection
                && !candidate.feasible
                && may_reject_outside_stock_and_routes
                && !candidate.ports.is_empty()
            {
                ensure!(
                    candidate.objective_ranks.is_none()
                        && candidate.rejection.is_some()
                        && candidate.isolation_findings == 0
                        && candidate.constraint_warnings == 0,
                    "fixed-route stock candidate {ordinal} carries invalid rejection metadata"
                );
                candidate
                    .constraint_failure
                    .as_ref()
                    .context("fixed-route stock candidate lacked a typed failure")?
                    .validate()?;
            } else {
                ensure!(
                    !candidate.feasible
                        && candidate.rejection.as_deref() == Some(explanation.as_str())
                        && candidate.constraint_failure.as_ref() == Some(typed),
                    "fixed-route stock candidate {ordinal} rejection differs from the authored pathway and stock"
                );
            }
        } else if candidate.feasible {
            ensure!(
                candidate.rejection.is_none(),
                "fixed-route stock candidate {ordinal} carries a spurious rejection"
            );
            if optimum.is_some_and(|winner| candidate.ports == winner.ports) {
                ensure!(
                    candidate.isolation_findings == selected_isolation,
                    "fixed-route stock candidate {ordinal} carries invalid isolation findings"
                );
            }
            if let Some(&prev) = isolation_by_ports.get(candidate.ports.as_slice()) {
                ensure!(
                    candidate.isolation_findings == prev,
                    "fixed-route stock candidate {ordinal} carries inconsistent isolation findings"
                );
            } else {
                isolation_by_ports.insert(candidate.ports.as_slice(), candidate.isolation_findings);
            }
            if stocks > 1 {
                proofs.stock_picks.entry(cand_index).or_insert_with(|| {
                    slots
                        .iter()
                        .zip(&picks)
                        .map(|(s, p)| (s.target.clone(), (*p).to_owned()))
                        .collect()
                });
            }
            if latency.is_none() {
                if let Some(expected_warnings) = replayed_warnings {
                    ensure!(
                        candidate.constraint_warnings == expected_warnings,
                        "fixed-route stock candidate {ordinal} warnings differ from optical replay"
                    );
                    proofs.verified_warnings.insert(cand_index);
                }
            } else {
                let w_key = (
                    candidate.ports.as_slice(),
                    candidate.routes.as_slice(),
                    stock_ordinal,
                );
                if let Some(&prev) = warnings_by_context.get(&w_key) {
                    ensure!(
                        candidate.constraint_warnings == prev,
                        "fixed-route stock candidate {ordinal} carries inconsistent warning counts"
                    );
                } else {
                    warnings_by_context.insert(w_key, candidate.constraint_warnings);
                }
            }
        } else {
            ensure!(
                may_reject_outside_stock_and_routes
                    && candidate.objective_ranks.is_none()
                    && candidate.rejection.is_some()
                    && candidate.isolation_findings == 0
                    && candidate.constraint_warnings == 0,
                "fixed-route stock candidate {ordinal} feasibility differs from the authored pathway and stock"
            );
            candidate
                .constraint_failure
                .as_ref()
                .context("fixed-route stock candidate lacked a typed failure")?
                .validate()?;
        }
        stock_ordinal += 1;
    }
    if (group_had_feasible || group_had_placements || group_had_routes || !has_outer_axes)
        && (require_complete_groups || !group_had_clean)
    {
        ensure!(
            stock_ordinal == stocks,
            "fixed-route stock resolution does not cover every authored stock"
        );
    }
    if let Some(winner) = optimum {
        ensure!(
            winner.isolation_findings == selected_isolation
                && winner.constraint_warnings == selected_warnings,
            "fixed-route stock winner isolation or warning counts differ from replay"
        );
    }
    Ok(())
}
