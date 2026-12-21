//! A finite named request whose candidate stocks differ only in authored length.

use crate::{build::passive_requirements::stock_modes, verilog_link_requests::Slot};
use anyhow::Result;
use fabric_verilog::constraints::{ConstraintProperty as P, ConstraintSet, Evaluated, ObjectKind};

pub(crate) const FACT: &str = "ranked_request_net_stock_bindings";

pub(crate) fn slot(root: &ConstraintSet) -> Result<Option<Slot<'_>>> {
    if !root.planes.is_empty()
        || !root.contracts.is_empty()
        || !root.wiring_rules.is_empty()
        || !root.obligations.iter().all(|clause| {
            (clause.property == P::AllowedCableStock && clause.kind == ObjectKind::Cell)
                || clause.property == P::ConnectorPositionMm
        })
        || root
            .obligations
            .iter()
            .filter(|clause| clause.property == P::ConnectorPositionMm)
            .count()
            != 2
    {
        return Ok(None);
    }
    let Some(mut slots) = crate::verilog_link_requests::named_stock_slots(root)? else {
        return Ok(None);
    };
    Ok((slots.len() == 1).then(|| slots.pop().expect("one named request")))
}

pub(crate) fn is_scoped_search(authored: &Evaluated) -> Result<bool> {
    let [binding] = authored.scoped.as_slice() else {
        return Ok(false);
    };
    Ok(authored.scoped_domains.is_empty()
        && binding.obligation.kind == ObjectKind::Net
        && binding.obligation.property == P::PreferredCableStock
        && !binding.has_set()
        && slot(&authored.root)?.is_some())
}

pub(crate) fn equivalent_except_length(alternatives: &stock_modes::StockBindings) -> Result<bool> {
    let Some(first) = alternatives.values().next() else {
        return Ok(false);
    };
    if stock_modes::length_proof(alternatives)?.is_none() {
        return Ok(false);
    }
    for (id, candidate) in alternatives {
        if crate::verilog_harness::is_harness(candidate)
            || crate::verilog_cable_rows::cable_length(id, candidate)?
                .0
                .is_none()
        {
            return Ok(false);
        }
    }
    Ok(alternatives.values().all(|candidate| {
        candidate.modes == first.modes
            && candidate.specification.modes == first.specification.modes
            && candidate
                .specification
                .terminals
                .iter()
                .map(|t| &t.modes)
                .eq(first.specification.terminals.iter().map(|t| &t.modes))
    }))
}

/// The two authored pin selectors locate exactly the two ends of the request.
pub(crate) fn positioned_ends(
    model: &fabric_model::normalized::Model,
    request: &str,
) -> Result<bool> {
    let Some(routes) = crate::build::fixed_routes_terms::stored_findings(model)? else {
        return Ok(false);
    };
    let [first, second] = routes.positions.as_slice() else {
        return Ok(false);
    };
    use crate::build::fixed_routes_terms::{assignment_classes, pin_classes};
    Ok(routes.assignments.is_empty()
        && !model.root_facts.contains_key(assignment_classes::FACT)
        && !model.root_facts.contains_key(pin_classes::FACT)
        && routes.splits == 0
        && first.connector != second.connector
        && routes.positions.iter().all(|end| {
            end.placements == 1
                && end.chain.is_empty()
                && end.ranges.is_empty()
                && end
                    .connector
                    .rsplit_once('/')
                    .is_some_and(|(owner, _)| owner == request)
        }))
}
