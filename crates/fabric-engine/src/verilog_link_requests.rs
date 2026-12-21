//! RT-ARCH-122: logical connection requests.
//!
//! A `link_request` specification is a nonhardware cell with two link
//! interfaces of one terminal each. It is never lowered itself: each request is
//! realized as exactly one cable stock from the hard set named by
//! `RT_ALLOWED_CABLE_STOCK` on the request cell. That clause is required;
//! `RT_PREFERRED_CABLE_STOCK` only ranks members of the allowed set through the
//! resolver objective of the same name and never supplies a stock. The realized
//! cable keeps the request's instance path as its identity, takes its length
//! and modes from the stock's own facts, and is then validated exactly like an
//! authored cable. No route is inferred: only `RT_REQUIRED_ROUTE` (or an
//! explicit `RT_ROUTE_SEGMENTS` pin) on the request cell assigns one.
//!
//! A stock is compatible with a request only when it is a two-ended cable whose
//! interface names are exactly the request's, each a link interface of one
//! fixed terminal. Request interface `a` binds stock interface `a`; nothing is
//! matched by order or connector. Every complete assignment of requests to
//! allowed stocks is one resolver candidate in canonical order (requests by
//! canonical path, stocks by specification ID), under the shared search budget.
use crate::verilog_constraints::ConstraintRejection;
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintSet, ConstraintValue,
        ObjectKind,
    },
    specification::{
        ComponentKind, ComponentSpecification, Granularity, SpecificationRegistry, TerminalBinding,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Format of the persisted link-request realization section; the only accepted token.
pub const LINK_REQUEST_ENCODING: &str = "computwin.link-requests.v1";

/// One realized request: the captured request specification, the selected
/// stock and the origins of every allowed/preferred stock clause on the cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRealization {
    pub request: String,
    pub request_specification: ComponentSpecification,
    pub stock: String,
    pub sources: Vec<ConstraintOrigin>,
}

/// All realized requests of one compiled design, in canonical request order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRequests {
    pub encoding: String,
    pub realizations: Vec<LinkRealization>,
}
impl LinkRequests {
    pub fn is_empty(&self) -> bool {
        self.realizations.is_empty()
    }
}

/// Realizations at each own cell of a placing term, once for all its placements.
#[derive(Debug, Clone, PartialEq)]
pub struct TermLinkRequests {
    pub term: fabric_model::normalized::TermKey,
    pub count: u128,
    pub fact: LinkRequests,
}

#[doc(hidden)]
pub fn decode_term_fact(text: &str) -> Result<LinkRequests> {
    let report: LinkRequests = serde_json::from_str(text).context("decode term link requests")?;
    fabric_model::format_id::admit_format("link request", &report.encoding, LINK_REQUEST_ENCODING)
        .map_err(anyhow::Error::msg)?;
    ensure!(!report.is_empty(), "a term link request fact is empty");
    ensure!(
        report
            .realizations
            .windows(2)
            .all(|rows| rows[0].request < rows[1].request),
        "term link requests are out of order or name one cell twice"
    );
    for request in &report.realizations {
        ensure!(
            request.request_specification.kind == ComponentKind::LinkRequest,
            "term realization {} does not capture a link_request specification",
            request.request
        );
    }
    Ok(report)
}

/// What one lowering observed about its stock candidate.
#[derive(Debug, Clone, Default)]
pub(crate) struct StockObservation {
    pub has_more: bool,
    pub exact_accepted: bool,
    named_term_request: Option<NamedStockCandidate>,
    exact_shortage: Option<ConstraintRejection>,
    fixed_route_stock: bool,
}

#[derive(Debug, Clone)]
struct NamedStockCandidate {
    requests: Vec<String>,
    has_more: bool,
}

type SearchState = (usize, Option<StockObservation>);
thread_local! {
    /// The resolver's selected stock candidate for the lowering on this
    /// thread. Absent outside the resolver: candidate zero.
    static STOCK_SEARCH: std::cell::RefCell<Option<SearchState>> =
        const { std::cell::RefCell::new(None) };
}

/// Run one lowering against canonical stock candidate `ordinal`.
pub(crate) fn with_stock_candidate<T>(
    ordinal: usize,
    lower: impl FnOnce() -> T,
) -> (T, Option<StockObservation>) {
    struct Restore(Option<SearchState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            STOCK_SEARCH.with(|search| *search.borrow_mut() = previous);
        }
    }
    let _restore = Restore(STOCK_SEARCH.with(|search| search.replace(Some((ordinal, None)))));
    let value = lower();
    let observation = STOCK_SEARCH.with(|search| {
        search
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.1.take())
    });
    (value, observation)
}

pub(crate) fn stock_candidate_ordinal(
    count: usize,
    named_term_request: Option<&str>,
) -> Result<usize> {
    candidate_ordinal(
        count,
        named_term_request.map(|request| vec![request.to_owned()]),
    )
}

pub(crate) fn candidate_ordinal(count: usize, requests: Option<Vec<String>>) -> Result<usize> {
    STOCK_SEARCH.with(|search| {
        let mut search = search.borrow_mut();
        let ordinal = search.as_ref().map_or(0, |state| state.0);
        ensure!(
            ordinal < count,
            "cable stock candidate {ordinal} does not exist"
        );
        if let Some((_, observation)) = search.as_mut() {
            let has_more = ordinal + 1 < count;
            *observation = Some(StockObservation {
                has_more: requests.is_none() && has_more,
                exact_accepted: false,
                named_term_request: requests
                    .map(|requests| NamedStockCandidate { requests, has_more }),
                exact_shortage: None,
                fixed_route_stock: false,
            });
        }
        Ok(ordinal)
    })
}

/// This search has retained the alternatives for an independently fixed
/// pathway. The common route assessor may advance it on a typed rejection.
pub(crate) fn prove_fixed_route_stock() {
    STOCK_SEARCH.with(|search| {
        if let Some((_, Some(observation))) = search.borrow_mut().as_mut() {
            observation.fixed_route_stock = true;
        }
    });
}

pub(crate) fn fixed_route_stock_proved() -> bool {
    STOCK_SEARCH.with(|search| {
        search
            .borrow()
            .as_ref()
            .and_then(|(_, observation)| observation.as_ref())
            .is_some_and(|observation| observation.fixed_route_stock)
    })
}

/// The completed named candidate supplies an assessment and may open its next stock.
pub(crate) fn record_exact_stock_acceptance(continue_search: bool) {
    STOCK_SEARCH.with(|search| {
        if let Some((_, Some(observation))) = search.borrow_mut().as_mut() {
            if let Some(candidate) = &observation.named_term_request {
                observation.has_more = continue_search && candidate.has_more;
                observation.exact_accepted = true;
            }
        }
    });
}

/// An incomplete physical input stops resolution. Retain the candidate
/// label the independent search reports for that input.
pub(crate) fn record_incomplete_stock_input() {
    STOCK_SEARCH.with(|search| {
        if let Some((_, Some(observation))) = search.borrow_mut().as_mut() {
            if let Some(candidate) = &observation.named_term_request {
                observation.has_more = candidate.has_more;
            }
        }
    });
}

/// The shared physical check witnessed a rejected selected cable. A named
/// search may advance that candidate once the same typed rejection returns.
pub(crate) fn record_checked_stock_rejection(cable: &str, failure: &anyhow::Error) {
    record_exact_stock_rejection(Some(cable), failure);
}

/// The proved physical rack-placement rejection applies to this entire stock
/// candidate. Keep the rack candidate's place in the outer/inner ordering.
pub(crate) fn record_exact_rack_rejection(failure: &anyhow::Error) {
    record_exact_stock_rejection(None, failure);
}

/// An exact passive route check governs the joint stock candidate.
pub(crate) fn record_stock_route_rejection(failure: &anyhow::Error) {
    record_exact_stock_rejection(None, failure);
}

fn record_exact_stock_rejection(cable: Option<&str>, failure: &anyhow::Error) {
    STOCK_SEARCH.with(|search| {
        if let Some((_, Some(observation))) = search.borrow_mut().as_mut() {
            if let Some(candidate) = observation.named_term_request.as_ref().filter(|candidate| {
                cable.is_none_or(|cable| candidate.requests.iter().any(|request| request == cable))
            }) {
                let rejection = failure.downcast_ref::<ConstraintRejection>().cloned();
                // Advertise another term candidate only once this candidate
                // has a proved verdict for its own requested cable.
                observation.has_more = rejection.is_some() && candidate.has_more;
                observation.exact_shortage = rejection;
            }
        }
    });
}

pub(crate) fn proved_stock_rejection(failure: &anyhow::Error) -> bool {
    let Some(rejection) = failure.downcast_ref::<ConstraintRejection>() else {
        return false;
    };
    STOCK_SEARCH.with(|search| {
        search
            .borrow()
            .as_ref()
            .and_then(|state| state.1.as_ref())
            .is_some_and(|observation| observation.exact_shortage.as_ref() == Some(rejection))
    })
}

pub(crate) fn ranks_stock_with_route(objectives: &[String]) -> bool {
    ranks_stock_with(objectives, "RT_PREFERRED_ROUTE")
}

fn ranks_stock_with(objectives: &[String], axis: &str) -> bool {
    objectives
        .iter()
        .any(|objective| objective == "RT_PREFERRED_CABLE_STOCK")
        && objectives.iter().any(|objective| objective == axis)
}

pub(crate) fn stock_property(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::AllowedCableStock | ConstraintProperty::PreferredCableStock
    )
}

fn is_stock_clause(clause: &ConstraintObligation) -> bool {
    clause.kind == ObjectKind::Cell && stock_property(clause.property)
}

/// One allowed clause on a single named cell and no other stock clause.
pub(crate) fn named_allowed_stock_axis(
    constraints: &ConstraintSet,
) -> Option<&ConstraintObligation> {
    let mut clauses = constraints
        .obligations
        .iter()
        .filter(|clause| stock_property(clause.property));
    let allowed = clauses.next()?;
    (allowed.property == ConstraintProperty::AllowedCableStock
        && allowed.kind == ObjectKind::Cell
        && clauses.next().is_none())
    .then_some(allowed)
}

/// The complete one-request choice axis covered by the structural producer.
pub(crate) fn named_stock_axis(
    constraints: &ConstraintSet,
) -> Option<(&ConstraintObligation, (usize, &ConstraintObligation))> {
    use ConstraintProperty::{AllowedCableStock, PreferredCableStock};
    let mut clauses = constraints
        .obligations
        .iter()
        .enumerate()
        .filter(|(_, clause)| stock_property(clause.property));
    let first = clauses.next()?;
    let second = clauses.next()?;
    let (allowed, preference) = if first.1.property == AllowedCableStock {
        (first.1, second)
    } else {
        (second.1, first)
    };
    (allowed.property == AllowedCableStock
        && preference.1.property == PreferredCableStock
        && allowed.kind == ObjectKind::Cell
        && preference.1.kind == ObjectKind::Cell
        && allowed.target == preference.1.target
        && clauses.next().is_none())
    .then_some((allowed, preference))
}

pub(crate) fn located<T>(clause: &ConstraintObligation, result: Result<T>) -> Result<T> {
    result.with_context(|| {
        format!(
            "{}: {} on {}",
            clause.source_description(),
            clause.property.name(),
            clause.target
        )
    })
}

/// A stock realizes a request only with the request's exact interface names,
/// each one link interface of one fixed terminal, on a two-ended cable.
pub(crate) fn compatible_stock(
    request: &ComponentSpecification,
    stock: &ComponentSpecification,
) -> Result<()> {
    ensure!(
        stock.kind == ComponentKind::Cable,
        "allowed stock {} is a {:?}, not cable stock",
        stock.id,
        stock.kind
    );
    ensure!(
        stock.terminals.len() == 2
            && stock.lane_groups.is_empty()
            && stock.breakouts.is_empty()
            && stock.cable.as_ref().is_none_or(|c| c.assembly.is_none()),
        "allowed stock {} is not a two-ended cable",
        stock.id
    );
    ensure!(
        stock.interfaces.keys().eq(request.interfaces.keys())
            && stock.interfaces.values().all(|interface| {
                interface.granularity == Granularity::Link
                    && matches!(&interface.binding, TerminalBinding::Fixed { terminals } if terminals.len() == 1)
            }),
        "allowed stock {} interfaces {:?} differ from link_request {} interfaces {:?}",
        stock.id,
        stock.interfaces.keys().collect::<Vec<_>>(),
        request.id,
        request.interfaces.keys().collect::<Vec<_>>()
    );
    Ok(())
}

pub(crate) fn stock_alternatives(clause: &ConstraintObligation) -> Result<&[String]> {
    let ConstraintValue::Alternatives(values) = &clause.value else {
        bail!("cable stock requires specification IDs")
    };
    ensure!(
        !values.is_empty()
            && values.iter().all(|v| !v.is_empty())
            && values.iter().collect::<BTreeSet<_>>().len() == values.len(),
        "cable stock alternatives must be distinct and nonempty"
    );
    Ok(values)
}

pub(crate) fn validate_stock_id(
    clause: &ConstraintObligation,
    request: &ComponentSpecification,
    registry: &SpecificationRegistry,
    id: &str,
) -> Result<()> {
    located(
        clause,
        (|| {
            let stock = registry
                .components
                .get(id)
                .with_context(|| format!("unknown cable stock specification {id}"))?;
            compatible_stock(request, stock)
        })(),
    )
}

pub(crate) struct Slot<'a> {
    pub(crate) target: String,
    pub(crate) allowed: BTreeSet<String>,
    pub(crate) clauses: Vec<&'a ConstraintObligation>,
}

impl Slot<'_> {
    pub(crate) fn sources(&self) -> Vec<ConstraintOrigin> {
        crate::verilog_route_choice::clause_sources(self.clauses.iter().copied())
    }

    pub(crate) fn preferences(&self) -> impl Iterator<Item = &ConstraintObligation> {
        self.clauses
            .iter()
            .copied()
            .filter(|clause| clause.property == ConstraintProperty::PreferredCableStock)
    }
}

/// The ordered root-declared stock product. A scoped clause or a net cannot
/// be reconstructed from these named cells alone.
pub(crate) fn named_stock_slots(constraints: &ConstraintSet) -> Result<Option<Vec<Slot<'_>>>> {
    let clauses = constraints
        .obligations
        .iter()
        .filter(|clause| stock_property(clause.property));
    if clauses
        .clone()
        .any(|clause| clause.kind != ObjectKind::Cell)
    {
        return Ok(None);
    }
    let targets = clauses
        .map(|clause| clause.target.as_str())
        .collect::<BTreeSet<_>>();
    if targets.is_empty() {
        return Ok(None);
    }
    Ok(Some(slots(constraints, targets.into_iter())?))
}

/// The ordered root-declared cell stock product, ignoring any Net-targeted
/// stock clauses that coexist with named link requests.
pub(crate) fn cell_stock_slots(constraints: &ConstraintSet) -> Result<Option<Vec<Slot<'_>>>> {
    let targets = constraints
        .obligations
        .iter()
        .filter(|clause| is_stock_clause(clause))
        .map(|clause| clause.target.as_str())
        .collect::<BTreeSet<_>>();
    if targets.is_empty() {
        return Ok(None);
    }
    Ok(Some(slots(constraints, targets.into_iter())?))
}

/// Every request with its allowed intersection; every cell stock clause must
/// name a request, and every request needs at least one allowed clause.
fn slots<'a, 'p>(
    constraints: &'a ConstraintSet,
    requests: impl Iterator<Item = &'p str>,
) -> Result<Vec<Slot<'a>>> {
    let mut slots: BTreeMap<String, Slot> = requests
        .map(|path| {
            (
                path.to_owned(),
                Slot {
                    target: path.to_owned(),
                    allowed: BTreeSet::new(),
                    clauses: Vec::new(),
                },
            )
        })
        .collect();
    let mut constrained = BTreeSet::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|c| is_stock_clause(c))
    {
        located(
            clause,
            (|| -> Result<()> {
                let slot = slots.get_mut(&clause.target).with_context(|| {
                    format!(
                        "cable stock on cell {} requires a link_request cell",
                        clause.target
                    )
                })?;
                let values = stock_alternatives(clause)?;
                if clause.property == ConstraintProperty::AllowedCableStock {
                    let set: BTreeSet<String> = values.iter().cloned().collect();
                    // Distinct authored sets intersect; identical sets are idempotent.
                    slot.allowed = if constrained.insert(clause.target.clone()) {
                        set
                    } else {
                        slot.allowed.intersection(&set).cloned().collect()
                    };
                }
                slot.clauses.push(clause);
                Ok(())
            })(),
        )?;
    }
    for path in slots.keys() {
        ensure!(
            constrained.contains(path),
            "link_request {path} requires RT_ALLOWED_CABLE_STOCK on its cell; \
             RT_PREFERRED_CABLE_STOCK only ranks allowed stock and never supplies one"
        );
    }
    Ok(slots.into_values().collect())
}

pub(crate) fn candidate_count(slots: &[Slot]) -> Result<usize> {
    slots
        .iter()
        .try_fold(1usize, |count, slot| {
            count.checked_mul(slot.allowed.len().max(1))
        })
        .ok_or_else(|| {
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(
                "cable stock candidate cardinality overflow".into(),
            )
            .into()
        })
}

pub(crate) fn ensure_stock_intersections(
    slots: &[Slot],
    constraints: &ConstraintSet,
) -> Result<()> {
    for slot in slots {
        if slot.allowed.is_empty() {
            return Err(ConstraintRejection::new(format!(
                "allowed cable stock on link_request {} has an empty intersection",
                slot.target
            ))
            .with_obligations(
                slot.clauses
                    .iter()
                    .copied()
                    .filter(|c| c.property == ConstraintProperty::AllowedCableStock),
                constraints,
            )
            .into());
        }
    }
    Ok(())
}

/// Mixed-radix decoding in canonical path order, last request least significant.
pub(crate) fn stock_picks<'a>(slots: &'a [Slot], mut ordinal: usize) -> Result<Vec<&'a str>> {
    let mut picks = Vec::with_capacity(slots.len());
    for slot in slots.iter().rev() {
        let radix = slot.allowed.len();
        ensure!(radix != 0, "stock candidate has an empty domain");
        let pick = slot
            .allowed
            .iter()
            .nth(ordinal % radix)
            .context("stock candidate has no alternative")?;
        picks.push(pick.as_str());
        ordinal /= radix;
    }
    ensure!(ordinal == 0, "stock candidate ordinal exceeds its domains");
    picks.reverse();
    Ok(picks)
}

pub(crate) fn stock_preferences(
    slots: &[Slot],
    picks: &[&str],
) -> Result<Vec<crate::verilog_constraints::PreferenceAssessment>> {
    slots
        .iter()
        .zip(picks)
        .flat_map(|(slot, stock)| {
            slot.preferences()
                .map(move |clause| crate::verilog_constraints::assess_named_stock(clause, stock))
        })
        .collect()
}

/// Source-free recheck: every realization names a captured link_request
/// specification, its cell carries a compatible captured stock inside the
/// authored allowed intersection, and every cell stock clause names a
/// recorded request. Selection rank is rechecked by the preference validator.
#[doc(hidden)]
pub fn validate_persisted(
    requests: &LinkRequests,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<()> {
    // An absent section decodes to the empty default, which carries no token.
    if !requests.encoding.is_empty() || !requests.realizations.is_empty() {
        fabric_model::format_id::admit_format(
            "link request",
            &requests.encoding,
            LINK_REQUEST_ENCODING,
        )
        .map_err(anyhow::Error::msg)?;
    }
    let mut specifications = BTreeMap::new();
    for realization in &requests.realizations {
        let request = &realization.request_specification;
        ensure!(
            request.kind == ComponentKind::LinkRequest,
            "persisted realization {} does not capture a link_request specification",
            realization.request
        );
        request
            .validate()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        ensure!(
            specifications
                .insert(realization.request.clone(), request)
                .is_none(),
            "duplicate persisted link_request {}",
            realization.request
        );
        let actual = components.get(&realization.request).with_context(|| {
            format!(
                "persisted link_request {} has no captured stock",
                realization.request
            )
        })?;
        ensure!(
            actual.specification.id == realization.stock,
            "persisted link_request {} stock {} differs from its captured cable {}",
            realization.request,
            realization.stock,
            actual.specification.id
        );
        compatible_stock(request, &actual.specification)?;
    }
    let slots = slots(constraints, specifications.keys().map(String::as_str))?;
    for (slot, realization) in slots.iter().zip(&requests.realizations) {
        ensure!(
            slot.target == realization.request,
            "persisted link_request order differs from canonical request order"
        );
        ensure!(
            slot.allowed.contains(&realization.stock),
            "persisted link_request {} stock {} is outside its allowed stock set",
            slot.target,
            realization.stock
        );
        ensure!(
            slot.sources() == realization.sources,
            "persisted link_request {} sources differ from its authored stock clauses",
            slot.target
        );
    }
    Ok(())
}
