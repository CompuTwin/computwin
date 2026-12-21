//! Named request stock against authored physical pathways.

use crate::build::passive_requirements::stock_modes::{self, StockBindings};
use crate::build::scoped::net_bindings::installed_stock::request;
use crate::build::BuildCx;
use crate::verilog_link_requests::{named_stock_slots, Slot};
use anyhow::Result;
use fabric_verilog::constraints::{
    ConstraintProperty as P, ConstraintSet, ConstraintValue, Evaluated, ObjectKind,
};
use fabric_verilog::{elaborate::BlockDesign, specification::SpecificationRegistry};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "fixed_route_stock_bindings";

pub(crate) fn has_required_route(root: &ConstraintSet) -> bool {
    root.obligations
        .iter()
        .any(|clause| clause.property == P::RequiredRoute)
}

pub(crate) fn named_slots(root: &ConstraintSet) -> Result<Option<Vec<Slot<'_>>>> {
    slots(root, false)
}

pub(crate) fn paired_slots(root: &ConstraintSet) -> Result<Option<Vec<Slot<'_>>>> {
    Ok(slots(root, true)?
        .filter(|slots| crate::verilog_route_choice::exact_named_product(root, slots)))
}

fn slots(root: &ConstraintSet, ranks_routes: bool) -> Result<Option<Vec<Slot<'_>>>> {
    let required = has_required_route(root);
    if required
        && (!root.domains.is_empty()
            || !root.planes.is_empty()
            || !root.contracts.is_empty()
            || !root.wiring_rules.is_empty())
    {
        return Ok(None);
    }
    if !required
        && !root
            .obligations
            .iter()
            .any(|clause| clause.property == P::RouteSegments)
    {
        return Ok(None);
    }
    let mut segments = BTreeSet::new();
    let mut policies = BTreeSet::new();
    let mut multiple_required_routes = false;
    for clause in &root.obligations {
        match clause.property {
            P::RouteSegments if !required && clause.kind == ObjectKind::Cell => {
                segments.insert(clause.target.as_str());
            }
            P::RequiredRoute
                if clause.kind == ObjectKind::Cell && segments.insert(clause.target.as_str()) =>
            {
                let ConstraintValue::Alternatives(values) = &clause.value else {
                    return Ok(None);
                };
                if values.is_empty() {
                    return Ok(None);
                }
                multiple_required_routes |= values.len() > 1;
            }
            P::RoutePolicy if clause.kind == ObjectKind::Cell => {
                policies.insert(clause.target.as_str());
            }
            P::PreferredRoute if ranks_routes => {}
            P::AllowedCableStock | P::PreferredCableStock | P::ConnectorPositionMm => {}
            // Orthogonal placement/device/port/isolation clauses do not alter cable stock.
            P::AllowedRackU
            | P::PreferredRackU
            | P::RackU
            | P::PositionMm
            | P::RotationDeg
            | P::OrientationAxes
            | P::Row
            | P::AllowedDevices
            | P::PreferredDevice
            | P::PhysicalPort
            | P::PreferredPort
            | P::ContractSeverity
            | P::Placement
            | P::NoConnect
            | P::ReferenceDesignator
            | P::SwitchTier => {}
            // Extra cable, optical or latency rules can depend on the
            // candidate stock. This replay covers an independent stock axis.
            _ => return Ok(None),
        }
    }
    if segments != policies {
        return Ok(None);
    }
    let Some(slots) = named_stock_slots(root)? else {
        return Ok(None);
    };
    let ranked = slots.iter().any(|slot| slot.preferences().next().is_some());
    if ((!required || multiple_required_routes) && !ranked)
        || (multiple_required_routes
            && segments
                .iter()
                .any(|target| !slots.iter().any(|slot| slot.target == *target)))
        || !slots.iter().any(|slot| slot.allowed.len() > 1)
        || slots
            .iter()
            .any(|slot| slot.allowed.len() > 1 && !segments.contains(slot.target.as_str()))
    {
        return Ok(None);
    }
    Ok(Some(slots))
}

pub(crate) fn bind(
    blocks: &BlockDesign,
    registry: &SpecificationRegistry,
    authored: &Evaluated,
    ranks_routes: bool,
) -> Result<Option<BTreeMap<String, StockBindings>>> {
    if !authored.scoped.is_empty() {
        return Ok(None);
    }
    let slots = if ranks_routes {
        paired_slots(&authored.root)?
    } else {
        named_slots(&authored.root)?
    };
    let Some(slots) = slots else {
        return Ok(None);
    };
    let Some(alternatives) =
        stock_modes::bind_alternatives(&BuildCx::for_compilation(blocks, registry)?, slots)?
    else {
        return Ok(None);
    };
    Ok(equivalent(&alternatives)?.then_some(alternatives))
}

pub(crate) fn equivalent(alternatives: &BTreeMap<String, StockBindings>) -> Result<bool> {
    for choices in alternatives.values() {
        if choices.len() > 1 && !request::equivalent_except_length(choices)? {
            return Ok(false);
        }
    }
    Ok(true)
}
