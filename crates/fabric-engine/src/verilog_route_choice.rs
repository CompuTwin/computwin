//! Explicitly permitted physical cable routes as a resolved choice.
//!
//! `RT_REQUIRED_ROUTE` names the hard set of permitted ordered pathway-segment
//! routes for one exact specified Cable cell. Each route is one Tcl list item
//! spelled as canonical single-space-separated segment identities. Each complete
//! assignment of the unpinned cables is a candidate in canonical order (cables by
//! canonical path, routes by lexicographic segment list). It is applied as an
//! ordinary fixed route and validated by the unchanged native fixed-route
//! assessment. `RT_ROUTE_SEGMENTS` pins a cable; a pin outside the permitted set
//! is a hard conflict. `RT_PREFERRED_ROUTE` only ranks permitted routes. This is
//! complete enumeration under the shared resolution budget, not a route
//! optimizer: no route is synthesized from geometry or pathway costs.
use crate::verilog_constraints::ConstraintRejection;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{normalized::TermKey, FabricDef};
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintSet, ConstraintValue,
        ObjectKind,
    },
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet};

/// One selected route for a cable with permitted alternatives.
/// `pinned` records an authored `RT_ROUTE_SEGMENTS` inside the permitted set.
/// `sources` are the producer-reported origins of every authored clause that
/// bounded this decision (`RT_REQUIRED_ROUTE` sets and any `RT_ROUTE_SEGMENTS`
/// pin), sorted and distinct, so the choice explains which authored lines made
/// it permitted or fixed. They are rechecked against the normalized constraints
/// on source-free reload.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteChoice {
    pub target: String,
    pub segments: Vec<String>,
    pub pinned: bool,
    pub sources: Vec<ConstraintOrigin>,
}

/// Rank of the selected route in one authored `RT_PREFERRED_ROUTE` list.
/// A permitted route absent from the list has rank equal to its length.
/// `sources` are the origins of that one preference clause.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutePreferenceAssessment {
    pub target: String,
    pub segments: Vec<String>,
    pub rank: u64,
    pub sources: Vec<ConstraintOrigin>,
}

/// Sorted distinct origins of a set of clauses: the source-bound explanation
/// of one decision.
pub(crate) fn clause_sources<'a>(
    clauses: impl IntoIterator<Item = &'a ConstraintObligation>,
) -> Vec<ConstraintOrigin> {
    clauses
        .into_iter()
        .flat_map(|clause| clause.origins.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// What one lowering observed about its route candidate.
#[derive(Debug, Clone, Default)]
pub(crate) struct RouteObservation {
    pub choices: Vec<RouteChoice>,
    pub assessments: Vec<RoutePreferenceAssessment>,
    pub has_more: bool,
    pub term_ranks: Option<Vec<(u64, u128)>>,
}

type SearchState = (usize, Option<RouteObservation>);
thread_local! {
    /// The resolver's selected route candidate for the lowering on this
    /// thread. Absent outside the resolver: candidate zero.
    static ROUTE_SEARCH: std::cell::RefCell<Option<SearchState>> =
        const { std::cell::RefCell::new(None) };
    static FOLDED_ROUTE_PICKS: std::cell::RefCell<Option<BTreeMap<String, Vec<String>>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn with_folded_route_picks<T>(
    picks: BTreeMap<String, Vec<String>>,
    f: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<BTreeMap<String, Vec<String>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            FOLDED_ROUTE_PICKS.with(|picks| *picks.borrow_mut() = previous);
        }
    }
    let _restore = Restore(FOLDED_ROUTE_PICKS.with(|slot| slot.replace(Some(picks))));
    f()
}

/// Run one lowering against canonical route candidate `ordinal`.
pub(crate) fn with_route_candidate<T>(
    ordinal: usize,
    lower: impl FnOnce() -> T,
) -> (T, Option<RouteObservation>) {
    struct Restore(Option<SearchState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            ROUTE_SEARCH.with(|search| *search.borrow_mut() = previous);
        }
    }
    let _restore = Restore(ROUTE_SEARCH.with(|search| search.replace(Some((ordinal, None)))));
    let value = lower();
    let observation = ROUTE_SEARCH.with(|search| {
        search
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.1.take())
    });
    (value, observation)
}

/// One permitted route: canonical single-space-separated distinct segment IDs.
fn parse_route(text: &str) -> Result<Vec<String>> {
    let segments: Vec<String> = text.split(' ').map(str::to_owned).collect();
    ensure!(
        segments
            .iter()
            .all(|s| !s.is_empty() && !s.chars().any(char::is_whitespace)),
        "permitted route {text:?} must be a canonical single-space-separated list of segment identities"
    );
    ensure!(
        segments.iter().collect::<BTreeSet<_>>().len() == segments.len(),
        "permitted route {text:?} requires distinct ordered segments"
    );
    Ok(segments)
}

struct Slot<'a> {
    target: String,
    allowed: BTreeSet<Vec<String>>,
    pin: Option<Vec<String>>,
    clauses: Vec<&'a ConstraintObligation>,
}
impl Slot<'_> {
    /// Canonical alternatives; a pin fixes the slot to its authored route.
    fn domain(&self) -> Vec<Vec<String>> {
        match &self.pin {
            Some(pin) => vec![pin.clone()],
            None => self.allowed.iter().cloned().collect(),
        }
    }
}

fn located<T>(clause: &ConstraintObligation, result: Result<T>) -> Result<T> {
    result.with_context(|| {
        format!(
            "{}: {} on {}",
            clause.source_description(),
            clause.property.name(),
            clause.target
        )
    })
}

fn slots(constraints: &ConstraintSet) -> Result<Vec<Slot<'_>>> {
    let mut slots = BTreeMap::<String, Slot>::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::RequiredRoute {
            continue;
        }
        located(
            clause,
            (|| -> Result<()> {
                ensure!(
                    clause.kind == ObjectKind::Cell,
                    "permitted routes require an exact specified Cable cell"
                );
                let ConstraintValue::Alternatives(values) = &clause.value else {
                    bail!("permitted routes require a set of ordered segment lists")
                };
                ensure!(!values.is_empty(), "permitted route set must be nonempty");
                let set = values
                    .iter()
                    .map(|v| parse_route(v))
                    .collect::<Result<BTreeSet<_>>>()?;
                ensure!(set.len() == values.len(), "duplicate permitted route");
                let slot = slots.entry(clause.target.clone()).or_insert_with(|| Slot {
                    target: clause.target.clone(),
                    allowed: set.clone(),
                    pin: None,
                    clauses: Vec::new(),
                });
                // Distinct authored sets intersect; repeated identical sets are idempotent.
                slot.allowed = slot.allowed.intersection(&set).cloned().collect();
                slot.clauses.push(clause);
                Ok(())
            })(),
        )?;
    }
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::RouteSegments {
            continue;
        }
        if let Some(slot) = slots.get_mut(&clause.target) {
            let ConstraintValue::Alternatives(values) = &clause.value else {
                bail!("route pin requires ordered segments");
            };
            ensure!(
                !values.is_empty()
                    && values.iter().all(|v| !v.is_empty())
                    && values.iter().collect::<BTreeSet<_>>().len() == values.len(),
                "route requires distinct nonempty ordered segments"
            );
            ensure!(
                slot.pin.as_ref().is_none_or(|old| old == values),
                "conflicting ordered route segments on {}",
                clause.target
            );
            slot.pin = Some(values.clone());
            slot.clauses.push(clause);
        }
    }
    Ok(slots.into_values().collect())
}

fn assess(
    constraints: &ConstraintSet,
    slots: &[Slot],
    selected: &BTreeMap<&str, &Vec<String>>,
) -> Result<Vec<RoutePreferenceAssessment>> {
    let mut assessments = Vec::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::PreferredRoute {
            continue;
        }
        let assessment = located(
            clause,
            (|| -> Result<RoutePreferenceAssessment> {
                ensure!(
                    clause.kind == ObjectKind::Cell,
                    "route preference requires a Cable cell"
                );
                let slot = slots.iter().find(|s| s.target == clause.target).context(
                    "route preference requires RT_REQUIRED_ROUTE permitted alternatives, \
                     not a fixed or unconstrained route",
                )?;
                let ConstraintValue::Alternatives(order) = &clause.value else {
                    bail!("route preference requires ordered routes")
                };
                ensure!(!order.is_empty(), "route preference must be nonempty");
                let order = order
                    .iter()
                    .map(|v| parse_route(v))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    order.iter().collect::<BTreeSet<_>>().len() == order.len(),
                    "route preference alternatives must be distinct"
                );
                for route in &order {
                    ensure!(
                        slot.allowed.contains(route),
                        "preferred route {route:?} is outside the permitted set on {}",
                        clause.target
                    );
                }
                let segments = selected[clause.target.as_str()].clone();
                let rank = order
                    .iter()
                    .position(|v| *v == segments)
                    .unwrap_or(order.len());
                Ok(RoutePreferenceAssessment {
                    target: clause.target.clone(),
                    segments,
                    rank: u64::try_from(rank)?,
                    sources: clause_sources([clause]),
                })
            })(),
        )?;
        assessments.push(assessment);
    }
    assessments.sort_by(|a, b| a.target.cmp(&b.target));
    Ok(assessments)
}

/// Decode the current candidate, record the observation for the resolver and
/// return the selected route of every unpinned cable with permitted routes.
/// Input errors are design errors; a pin outside the permitted set, or an empty
/// permitted intersection, rejects the candidate as a hard conflict.
pub(crate) fn select(
    constraints: &ConstraintSet,
    components: &crate::verilog::BoundComponents,
) -> Result<BTreeMap<String, Vec<String>>> {
    select_by_kind(constraints, |target| {
        Ok(components.get(target).map(|bound| bound.specification.kind))
    })
}

pub(crate) fn select_by_kind(
    constraints: &ConstraintSet,
    mut kind_of: impl FnMut(&str) -> Result<Option<ComponentKind>>,
) -> Result<BTreeMap<String, Vec<String>>> {
    let slots = slots(constraints)?;
    for slot in &slots {
        ensure!(
            kind_of(&slot.target)? == Some(ComponentKind::Cable),
            "permitted routes on {} require an exact specified Cable cell",
            slot.target
        );
    }
    if let Some(picks) = FOLDED_ROUTE_PICKS.with(|slot| slot.borrow().clone()) {
        for slot in &slots {
            if let Some(pin) = &slot.pin {
                ensure!(
                    slot.allowed.contains(pin),
                    "RT_ROUTE_SEGMENTS on {} is outside its permitted routes",
                    slot.target
                );
            }
        }
        return Ok(picks);
    }
    let ordinal = ROUTE_SEARCH
        .with(|search| search.borrow().as_ref().map(|state| state.0))
        .unwrap_or(0);
    let (observation, _) = candidate(&slots, constraints, ordinal)?;
    let selected = observation
        .choices
        .iter()
        .filter(|choice| !choice.pinned)
        .map(|choice| (choice.target.clone(), choice.segments.clone()))
        .collect();
    ROUTE_SEARCH.with(|search| {
        if let Some(state) = search.borrow_mut().as_mut() {
            state.1 = Some(observation);
        }
    });
    for slot in &slots {
        let rejection = if slot.allowed.is_empty() {
            Some(format!(
                "permitted routes on {} have an empty intersection",
                slot.target
            ))
        } else {
            slot.pin
                .as_ref()
                .filter(|pin| !slot.allowed.contains(*pin))
                .map(|pin| {
                    format!(
                        "RT_ROUTE_SEGMENTS {pin:?} on {} is outside its permitted routes",
                        slot.target
                    )
                })
        };
        if let Some(message) = rejection {
            return Err(ConstraintRejection::new(message)
                .with_obligations(slot.clauses.iter().copied(), constraints)
                .into());
        }
    }
    Ok(selected)
}

/// The choices whose routes were actually assessed by this lowering.
pub(crate) fn observed_choices() -> Vec<RouteChoice> {
    ROUTE_SEARCH.with(|search| {
        search
            .borrow()
            .as_ref()
            .and_then(|(_, observation)| observation.as_ref())
            .map(|observation| observation.choices.clone())
            .unwrap_or_default()
    })
}

/// Decode the same declared choices when verifying the saved candidate array.
pub(crate) fn saved_candidate(
    constraints: &ConstraintSet,
    ordinal: usize,
) -> Result<(RouteObservation, usize)> {
    candidate(&slots(constraints)?, constraints, ordinal)
}

pub(crate) fn route_choice_property(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::RequiredRoute
            | ConstraintProperty::PreferredRoute
            | ConstraintProperty::RouteSegments
    )
}

pub(crate) fn has_route_choice_clauses(evaluated: &fabric_verilog::constraints::Evaluated) -> bool {
    let is_choice = |property| {
        matches!(
            property,
            ConstraintProperty::RequiredRoute | ConstraintProperty::PreferredRoute
        )
    };
    evaluated
        .root
        .obligations
        .iter()
        .any(|o| is_choice(o.property))
        || evaluated
            .scoped
            .iter()
            .any(|o| is_choice(o.obligation.property))
}

/// A root selector is returned as a set only for two or more matches. The
/// Tcl front end counts its opaque handle as one target during assignment, so
/// reject singleton fixed-route properties on a set before route planning or lowering.
pub(crate) fn reject_multi_target_fixed_routes(
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<()> {
    use fabric_verilog::constraint_diagnostics::{
        ConstraintDiagnostic, ConstraintDocument, ConstraintFailure, ConstraintFailureClass,
        ConstraintOperation, ConstraintSourceReference,
    };
    use fabric_verilog::constraints::ClauseTarget;

    let Some(entry) = evaluated.scoped.iter().find(|entry| {
        crate::verilog_fixed_routes::relevant(entry.obligation.property)
            && matches!(entry.obligation.target, ClauseTarget::Set(_))
    }) else {
        return Ok(());
    };
    let message = format!(
        "property {} requires exactly one target",
        entry.obligation.property.name()
    );
    let source_refs = entry
        .obligation
        .origins
        .first()
        .map(|origin| ConstraintSourceReference {
            document: ConstraintDocument {
                path: origin.file.clone(),
                sha256: evaluated.root.source_documents.get(&origin.file).cloned(),
            },
            line: origin.line,
        })
        .into_iter()
        .collect();
    Err(ConstraintFailure {
        class: ConstraintFailureClass::InvalidConstraint,
        diagnostics: vec![ConstraintDiagnostic {
            declarations: Vec::new(),
            rack_placement: None,
            code: ConstraintFailureClass::InvalidConstraint,
            message,
            source_refs,
            obligations: Vec::new(),
            operation: Some(ConstraintOperation {
                command: "assign_property".to_owned(),
                property: Some(entry.obligation.property.name().to_owned()),
                object_kind: Some(entry.obligation.kind),
                selector: None,
            }),
        }],
        context: None,
    }
    .into())
}

#[derive(Default)]
pub(crate) struct ScopedRoutePlan {
    pub(crate) independent: BTreeSet<TermKey>,
    pub(crate) variant_folded: bool,
}

/// Relaxed scoped route search plan: admits unrelated clauses, `RT_ROUTE_SEGMENTS`,
/// single-alternative routes, `ClauseTarget::Set`, and falls back to variant folding
/// when `size^count` overflows `usize`.
pub(crate) fn scoped_route_search_plan(
    cx: &crate::build::BuildCx<'_>,
    constraints: &fabric_verilog::constraints::Evaluated,
) -> Result<ScopedRoutePlan> {
    use ConstraintProperty::{PreferredRoute, RequiredRoute, RouteSegments};

    reject_multi_target_fixed_routes(constraints)?;
    let mut per_term = BTreeMap::<TermKey, (Vec<usize>, bool, bool)>::new();
    let sets = cx.get::<crate::build::scoped::ScopedSets>(crate::build::constraints::Whole)?;
    for (index, entry) in constraints.scoped.iter().enumerate() {
        let property = entry.obligation.property;
        if !matches!(property, RequiredRoute | PreferredRoute | RouteSegments) {
            continue;
        }
        let term = TermKey(entry.term);
        let (alts, has_set, has_choice) =
            per_term.entry(term).or_insert((Vec::new(), false, false));
        if matches!(property, RequiredRoute | PreferredRoute) {
            *has_choice = true;
        }
        if entry.has_set() {
            *has_set = true;
            if property == RequiredRoute {
                if let ConstraintValue::Alternatives(values) = &entry.obligation.value {
                    let count = sets.clauses[index]
                        .target
                        .as_ref()
                        .map_or(0, |s| sets.arena().count(&s.digest));
                    let reps = usize::try_from(count).unwrap_or(usize::MAX).max(1);
                    for _ in 0..reps.min(64) {
                        alts.push(values.len());
                    }
                    if count > 64 {
                        alts.push(usize::MAX);
                    }
                }
            }
            continue;
        }
        if property == RequiredRoute {
            if let ConstraintValue::Alternatives(values) = &entry.obligation.value {
                if entry.obligation.kind == ObjectKind::Cell && !values.is_empty() {
                    alts.push(values.len());
                }
            }
        }
    }
    per_term.retain(|_, (_, _, has_choice)| *has_choice);
    if per_term.is_empty() {
        return Ok(ScopedRoutePlan::default());
    }
    let mut overflow = false;
    let mut product = 1usize;
    let mut terms = BTreeSet::new();
    for (term, (alts, _, _)) in &per_term {
        let count = cx.ids().block(*term).placements;
        if count == 0 {
            continue;
        }
        terms.insert(*term);
        let Some(count_u32) = u32::try_from(count).ok() else {
            overflow = true;
            break;
        };
        for &size in alts {
            let Some(next) = size
                .checked_pow(count_u32)
                .and_then(|p| product.checked_mul(p))
            else {
                overflow = true;
                break;
            };
            product = next;
        }
        if overflow {
            break;
        }
    }
    if overflow {
        Ok(ScopedRoutePlan {
            independent: BTreeSet::new(),
            variant_folded: true,
        })
    } else {
        Ok(ScopedRoutePlan {
            independent: terms,
            variant_folded: false,
        })
    }
}

pub(crate) fn tile_iter_cmp<'a, A, B>(a: A, b: B) -> std::cmp::Ordering
where
    A: IntoIterator<Item = (&'a [u64], u128)>,
    B: IntoIterator<Item = (&'a [u64], u128)>,
{
    let mut it_a = a.into_iter();
    let mut it_b = b.into_iter();
    let mut pat_a: &[u64] = &[];
    let mut pat_b: &[u64] = &[];
    let (mut off_a, mut off_b) = (0usize, 0usize);
    let (mut rem_a, mut rem_b) = (0u128, 0u128);
    loop {
        while rem_a == 0 {
            let Some((pat, cnt)) = it_a.next() else {
                break;
            };
            if !pat.is_empty() && cnt > 0 {
                pat_a = pat;
                off_a = 0;
                rem_a = cnt
                    .checked_mul(pat.len() as u128)
                    .expect("folded rank tile length overflow");
            }
        }
        while rem_b == 0 {
            let Some((pat, cnt)) = it_b.next() else {
                break;
            };
            if !pat.is_empty() && cnt > 0 {
                pat_b = pat;
                off_b = 0;
                rem_b = cnt
                    .checked_mul(pat.len() as u128)
                    .expect("folded rank tile length overflow");
            }
        }
        match (rem_a > 0, rem_b > 0) {
            (false, false) => return std::cmp::Ordering::Equal,
            (false, true) => return std::cmp::Ordering::Less,
            (true, false) => return std::cmp::Ordering::Greater,
            (true, true) => {
                let shared = rem_a.min(rem_b);
                let p = pat_a.len();
                let q = pat_b.len();
                let visits = shared.min((p + q) as u128) as usize;
                for k in 0..visits {
                    let va = pat_a[(off_a + k) % p];
                    let vb = pat_b[(off_b + k) % q];
                    if va != vb {
                        return va.cmp(&vb);
                    }
                }
                off_a = ((off_a as u128 + shared) % (p as u128)) as usize;
                off_b = ((off_b as u128 + shared) % (q as u128)) as usize;
                rem_a -= shared;
                rem_b -= shared;
            }
        }
    }
}

pub(crate) fn tile_rle_cmp(a: &[(Vec<u64>, u128)], b: &[(Vec<u64>, u128)]) -> std::cmp::Ordering {
    tile_iter_cmp(
        a.iter().map(|(r, c)| (r.as_slice(), *c)),
        b.iter().map(|(r, c)| (r.as_slice(), *c)),
    )
}

/// Variant-folded route selection over `constraints`'s representative cables.
/// Updates `ROUTE_SEARCH` with the canonical choice & run-length rank vector and returns
/// the selected route segments per representative cable without mutating `constraints`.
pub(crate) fn select_terms_for_classes(
    constraints: &ConstraintSet,
    weight_of: impl Fn(&str) -> (u32, u128),
) -> Result<Option<BTreeMap<String, Vec<String>>>> {
    let parsed_slots = slots(constraints)?;
    if parsed_slots.is_empty() {
        return Ok(None);
    }
    let mut preferred_by_target = BTreeMap::<String, Vec<Vec<String>>>::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::PreferredRoute {
            continue;
        }
        located(
            clause,
            (|| -> Result<()> {
                ensure!(
                    clause.kind == ObjectKind::Cell,
                    "route preference requires a Cable cell"
                );
                ensure!(
                    parsed_slots.iter().any(|s| s.target == clause.target),
                    "route preference requires RT_REQUIRED_ROUTE permitted alternatives, \
                     not a fixed or unconstrained route"
                );
                let ConstraintValue::Alternatives(order) = &clause.value else {
                    bail!("route preference requires ordered routes")
                };
                ensure!(!order.is_empty(), "route preference must be nonempty");
                let order = order
                    .iter()
                    .map(|v| parse_route(v))
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    order.iter().collect::<BTreeSet<_>>().len() == order.len(),
                    "route preference alternatives must be distinct"
                );
                preferred_by_target.insert(clause.target.clone(), order);
                Ok(())
            })(),
        )?;
    }

    let mut route_slots = Vec::with_capacity(parsed_slots.len());
    let mut targets_by_key = Vec::with_capacity(parsed_slots.len());
    for (idx, slot) in parsed_slots.iter().enumerate() {
        let (term, weight) = weight_of(&slot.target);
        let key = fabric_model::variants::VariantKey {
            term,
            ordinal: u32::try_from(idx)?,
            facts: slot.target.clone(),
        };
        let preferred = preferred_by_target.remove(&slot.target).unwrap_or_default();
        targets_by_key.push((key.clone(), slot.target.clone()));
        route_slots.push(RouteSlot {
            key,
            allowed: slot.allowed.clone(),
            pin: slot.pin.clone(),
            preferred,
            weight,
            sources: clause_sources(slot.clauses.iter().copied()),
        });
    }

    // Check slot validity with ConstraintRejection before select_terms (matching select_by_kind).
    for slot in &parsed_slots {
        let rejection = if slot.allowed.is_empty() {
            Some(format!(
                "permitted routes on {} have an empty intersection",
                slot.target
            ))
        } else {
            slot.pin
                .as_ref()
                .filter(|pin| !slot.allowed.contains(*pin))
                .map(|pin| {
                    format!(
                        "RT_ROUTE_SEGMENTS {pin:?} on {} is outside its permitted routes",
                        slot.target
                    )
                })
        };
        if let Some(message) = rejection {
            return Err(ConstraintRejection::new(message)
                .with_obligations(slot.clauses.iter().copied(), constraints)
                .into());
        }
    }

    let ordinal = ROUTE_SEARCH
        .with(|search| search.borrow().as_ref().map(|state| state.0))
        .unwrap_or(0);
    let selected = select_terms(&route_slots, ordinal)?;
    let mut picked_by_target = BTreeMap::new();
    let mut choices = Vec::with_capacity(targets_by_key.len());
    for (key, target) in targets_by_key {
        let choice = &selected.choices[&key];
        if choice.pinned {
            // Mirror `select_by_kind`, which only maps unpinned targets.
        } else {
            picked_by_target.insert(target.clone(), choice.segments.clone());
        }
        choices.push(RouteChoice {
            target,
            segments: choice.segments.clone(),
            pinned: choice.pinned,
            sources: choice.sources.clone(),
        });
    }
    let parsed_slots = slots(constraints)?;
    let selected_map: BTreeMap<&str, &Vec<String>> = choices
        .iter()
        .map(|choice| (choice.target.as_str(), &choice.segments))
        .collect();
    let assessments = assess(constraints, &parsed_slots, &selected_map)?;
    ROUTE_SEARCH.with(|search| {
        if let Some(state) = search.borrow_mut().as_mut() {
            state.1 = Some(RouteObservation {
                choices,
                assessments,
                has_more: selected.has_more,
                term_ranks: Some(selected.ranks),
            });
        }
    });
    Ok(Some(picked_by_target))
}

/// An unranked search whose candidates differ only in the permitted physical pathways.
pub(crate) fn standalone_required_routes(constraints: &ConstraintSet) -> bool {
    constraints.domains.is_empty()
        && constraints.planes.is_empty()
        && constraints.contracts.is_empty()
        && constraints.wiring_rules.is_empty()
        && constraints
            .obligations
            .iter()
            .any(|clause| clause.property == ConstraintProperty::RequiredRoute)
        && constraints.obligations.iter().all(|clause| {
            super::verilog_fixed_routes::relevant(clause.property)
                && clause.property != ConstraintProperty::PreferredRoute
        })
}

/// Route candidates must name the exact request cells whose stocks are also
/// selected, with no relative selectors or independent placement/port axes.
pub(crate) fn exact_named_product(
    constraints: &ConstraintSet,
    stocks: &[crate::verilog_link_requests::Slot<'_>],
) -> bool {
    let mut has_required = false;
    let mut has_preference = false;
    for clause in &constraints.obligations {
        match clause.property {
            ConstraintProperty::RequiredRoute => has_required = true,
            ConstraintProperty::PreferredRoute => has_preference = true,
            _ => continue,
        }
        if clause.kind != ObjectKind::Cell
            || !stocks.iter().any(|slot| slot.target == clause.target)
        {
            return false;
        }
    }
    has_required && has_preference
}

fn candidate(
    slots: &[Slot<'_>],
    constraints: &ConstraintSet,
    ordinal: usize,
) -> Result<(RouteObservation, usize)> {
    let domains: Vec<Vec<Vec<String>>> = slots.iter().map(Slot::domain).collect();
    // Mixed-radix decoding, last cable least significant: canonical
    // lexicographic order over (cable, segment list).
    let count = domains
        .iter()
        .try_fold(1usize, |count, d| count.checked_mul(d.len().max(1)))
        .ok_or_else(|| {
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(
                "route candidate cardinality overflow".into(),
            )
        })?;
    ensure!(ordinal < count, "route candidate {ordinal} does not exist");
    let mut rest = ordinal;
    let mut picks: Vec<Option<&Vec<String>>> = vec![None; slots.len()];
    for (index, domain) in domains.iter().enumerate().rev() {
        if domain.is_empty() {
            continue;
        }
        picks[index] = Some(&domain[rest % domain.len()]);
        rest /= domain.len();
    }
    let selected: BTreeMap<&str, &Vec<String>> = slots
        .iter()
        .zip(&picks)
        .filter_map(|(slot, pick)| pick.map(|route| (slot.target.as_str(), route)))
        .collect();
    let complete = picks.iter().all(Option::is_some);
    let assessments = if complete {
        assess(constraints, slots, &selected)?
    } else {
        Vec::new()
    };
    let choices = slots
        .iter()
        .zip(&picks)
        .filter_map(|(slot, pick)| {
            pick.map(|segments| RouteChoice {
                target: slot.target.clone(),
                segments: segments.clone(),
                pinned: slot.pin.is_some(),
                sources: clause_sources(slot.clauses.iter().copied()),
            })
        })
        .collect();
    Ok((
        RouteObservation {
            choices,
            assessments,
            has_more: ordinal + 1 < count,
            term_ranks: None,
        },
        count,
    ))
}

/// The permitted routes of one variant of a Cable term (RT-ARCH-1017): every placement of the
/// variant shares one decision, so a slot is a variant and never a cable path. `allowed` is the
/// intersection of the variant's `RT_REQUIRED_ROUTE` sets, `preferred` the order of its
/// `RT_PREFERRED_ROUTE` list (empty without one), `weight` the placements of the variant.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct RouteSlot {
    pub key: fabric_model::variants::VariantKey,
    pub allowed: BTreeSet<Vec<String>>,
    pub pin: Option<Vec<String>>,
    pub preferred: Vec<Vec<String>>,
    pub weight: u128,
    pub sources: Vec<ConstraintOrigin>,
}

/// The route chosen for every placement of one variant.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct TermRouteChoice {
    pub segments: Vec<String>,
    pub pinned: bool,
    pub weight: u128,
    pub sources: Vec<ConstraintOrigin>,
}

/// The routes of one candidate, keyed by variant in canonical (term, ordinal) order, and the rank
/// vector the preferences give it, run-length coded as `(rank, count)` in the order the flat
/// vector has (cable order, which is variant order with each variant's placements together).
/// Vectors compare lexicographically, never as sums.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct RouteChoices {
    pub choices: BTreeMap<fabric_model::variants::VariantKey, TermRouteChoice>,
    pub ranks: Vec<(u64, u128)>,
    pub has_more: bool,
}

impl RouteChoices {
    /// The rank vector as flat lists it, for a test that compares with the flat build.
    #[cfg(test)]
    pub(crate) fn rank_vector(&self) -> Vec<u64> {
        self.ranks
            .iter()
            .flat_map(|(rank, count)| std::iter::repeat_n(*rank, *count as usize))
            .collect()
    }
}

/// [`select`] over variants: decode canonical route candidate `ordinal` (mixed radix over the
/// slots in variant order, last slot least significant) and return its choices with the
/// run-length rank vector. The number of candidates is the product over variants, bounded by
/// the authored `max_candidates` the caller counts against; it never depends on a placement count.
#[allow(dead_code)]
pub(crate) fn select_terms(slots: &[RouteSlot], ordinal: usize) -> Result<RouteChoices> {
    for slot in slots {
        ensure!(
            !slot.allowed.is_empty(),
            "permitted routes on {} have an empty intersection",
            slot.key.name("cable")
        );
        if let Some(pin) = &slot.pin {
            ensure!(
                slot.allowed.contains(pin),
                "RT_ROUTE_SEGMENTS {pin:?} on {} is outside its permitted routes",
                slot.key.name("cable")
            );
        }
        for route in &slot.preferred {
            ensure!(
                slot.allowed.contains(route),
                "preferred route {route:?} is outside the permitted set on {}",
                slot.key.name("cable")
            );
        }
    }
    let domains: Vec<Vec<&Vec<String>>> = slots
        .iter()
        .map(|slot| match &slot.pin {
            Some(pin) => vec![pin],
            None => slot.allowed.iter().collect(),
        })
        .collect();
    let count = domains
        .iter()
        .try_fold(1usize, |count, d| count.checked_mul(d.len()))
        .ok_or_else(|| {
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(
                "route candidate cardinality overflow".into(),
            )
        })?;
    ensure!(ordinal < count, "route candidate {ordinal} does not exist");
    let mut rest = ordinal;
    let mut picks: Vec<&Vec<String>> = Vec::with_capacity(slots.len());
    picks.resize(slots.len(), &EMPTY_ROUTE);
    for (index, domain) in domains.iter().enumerate().rev() {
        picks[index] = domain[rest % domain.len()];
        rest /= domain.len();
    }
    let mut out = RouteChoices {
        has_more: ordinal + 1 < count,
        ..RouteChoices::default()
    };
    for (slot, pick) in slots.iter().zip(picks) {
        if !slot.preferred.is_empty() {
            let rank = slot
                .preferred
                .iter()
                .position(|v| v == pick)
                .unwrap_or(slot.preferred.len()) as u64;
            match out.ranks.last_mut() {
                Some((last, n)) if *last == rank => *n += slot.weight,
                _ => out.ranks.push((rank, slot.weight)),
            }
        }
        out.choices.insert(
            slot.key.clone(),
            TermRouteChoice {
                segments: pick.clone(),
                pinned: slot.pin.is_some(),
                weight: slot.weight,
                sources: slot.sources.clone(),
            },
        );
    }
    Ok(out)
}

#[allow(dead_code)]
static EMPTY_ROUTE: Vec<String> = Vec::new();

#[cfg(test)]
mod term_tests {
    use super::*;
    use fabric_model::variants::VariantKey;

    fn route(text: &str) -> Vec<String> {
        parse_route(text).unwrap()
    }

    fn slot(term: u32, allowed: &[&str], preferred: &[&str], weight: u128) -> RouteSlot {
        RouteSlot {
            key: VariantKey {
                term,
                ordinal: 0,
                facts: String::new(),
            },
            allowed: allowed.iter().map(|r| route(r)).collect(),
            pin: None,
            preferred: preferred.iter().map(|r| route(r)).collect(),
            weight,
            sources: Vec::new(),
        }
    }

    /// The flat search over `weight` cables of one variant, as `select` decodes it: a product of
    /// one domain per cable, last cable least significant. Used as the oracle on a minimal copy.
    fn flat_picks(domain: &[Vec<String>], cables: usize, ordinal: usize) -> Vec<Vec<String>> {
        let mut rest = ordinal;
        let mut picks = vec![Vec::new(); cables];
        for pick in picks.iter_mut().rev() {
            *pick = domain[rest % domain.len()].clone();
            rest /= domain.len();
        }
        picks
    }

    /// The best candidate by the flat key (rank vector, first in enumeration order).
    fn flat_best(domain: &[Vec<String>], preferred: &[Vec<String>], cables: usize) -> Vec<u64> {
        let total = domain.len().pow(cables as u32);
        let rank = |r: &Vec<String>| -> u64 {
            preferred
                .iter()
                .position(|p| p == r)
                .unwrap_or(preferred.len()) as u64
        };
        (0..total)
            .map(|o| {
                flat_picks(domain, cables, o)
                    .iter()
                    .map(rank)
                    .collect::<Vec<_>>()
            })
            .min()
            .unwrap()
    }

    /// Law 1 (RT-ARCH-1017): over the candidates of a one-variant slot, the minimum rank vector
    /// is the flat minimum over the product of per-cable choices on a minimal copy (the variant
    /// placed 1, 2 and 3 times), rank vectors compared lexicographically and stored run-length.
    #[test]
    fn the_best_run_length_rank_vector_equals_the_flat_minimum_on_minimal_copies() {
        let allowed = ["a b", "c", "d e f"];
        let preferred = ["d e f", "a b"];
        for cables in 1..=3usize {
            let slots = [slot(1, &allowed, &preferred, cables as u128)];
            let domain: Vec<Vec<String>> = slots[0].allowed.iter().cloned().collect();
            let best = (0..domain.len())
                .map(|o| select_terms(&slots, o).unwrap())
                .map(|c| c.rank_vector())
                .min()
                .unwrap();
            assert_eq!(best, flat_best(&domain, &slots[0].preferred, cables));
        }
    }

    /// The candidate count of the term search is the product over variants, whatever the
    /// placements of each variant.
    #[test]
    fn the_candidate_count_does_not_depend_on_the_placements() {
        let few = [
            slot(1, &["a", "b"], &[], 1),
            slot(2, &["c", "d", "e"], &[], 1),
        ];
        let many = [
            slot(1, &["a", "b"], &[], 1_000_000_000_000),
            slot(2, &["c", "d", "e"], &[], 7),
        ];
        let count = |slots: &[RouteSlot]| {
            (0..)
                .take_while(|o| select_terms(slots, *o).is_ok())
                .count()
        };
        assert_eq!(count(&few), 6);
        assert_eq!(count(&many), 6);
    }

    /// Canonical order: variants in (term, ordinal) order, last variant least significant, routes
    /// ascending; the choices of ordinal 1 change the last variant first.
    #[test]
    fn candidates_are_in_canonical_mixed_radix_order() {
        let slots = [slot(1, &["a", "b"], &[], 1), slot(2, &["c", "d"], &[], 1)];
        let chosen = |o| {
            select_terms(&slots, o)
                .unwrap()
                .choices
                .values()
                .map(|c| c.segments.join(" "))
                .collect::<Vec<_>>()
        };
        assert_eq!(chosen(0), ["a", "c"]);
        assert_eq!(chosen(1), ["a", "d"]);
        assert_eq!(chosen(2), ["b", "c"]);
        assert!(select_terms(&slots, 4).is_err());
        assert!(!select_terms(&slots, 3).unwrap().has_more);
        assert!(select_terms(&slots, 2).unwrap().has_more);
    }

    #[test]
    fn a_pin_outside_the_permitted_set_is_refused() {
        let mut s = slot(1, &["a", "b"], &[], 1);
        s.pin = Some(route("z"));
        let error = select_terms(&[s], 0).unwrap_err();
        assert!(format!("{error:#}").contains("outside its permitted routes"));
    }
}

/// Every cable target with permitted routes; used to reject segment identities
/// that the space-separated route spelling cannot name unambiguously.
pub(crate) fn has_permitted_routes(constraints: &ConstraintSet) -> bool {
    constraints.obligations.iter().any(|o| {
        matches!(
            o.property,
            ConstraintProperty::RequiredRoute | ConstraintProperty::PreferredRoute
        )
    })
}

/// Source-free recheck of realized permitted routes: every unpinned cable with
/// permitted routes carries a member of its permitted set. Returns those routes;
/// the caller reprojects and reassesses them through the native validator.
pub(crate) fn realized(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::new();
    for slot in slots(constraints)? {
        ensure!(
            !slot.allowed.is_empty(),
            "persisted route has an empty permitted route set on {}",
            slot.target
        );
        if let Some(pin) = &slot.pin {
            ensure!(
                slot.allowed.contains(pin),
                "persisted RT_ROUTE_SEGMENTS on {} is outside its permitted routes",
                slot.target
            );
            continue;
        }
        let assignment = fabric
            .cable_route_assignments
            .iter()
            .find(|a| a.cable_id == slot.target)
            .with_context(|| format!("persisted permitted route missing at {}", slot.target))?;
        ensure!(
            slot.allowed.contains(&assignment.pathway_segments),
            "persisted route on {} is outside its permitted routes",
            slot.target
        );
        result.insert(slot.target, assignment.pathway_segments.clone());
    }
    Ok(result)
}

pub(crate) fn validate_saved_routes(
    resolution: &crate::verilog_resolution::ResolutionEvidence,
    constraints: &ConstraintSet,
    canonical: Option<&crate::verilog_resolution::CandidateOutcome>,
    fabric: &FabricDef,
) -> Result<()> {
    let slots = slots(constraints)?;
    let choices = &resolution.selected_routes;
    ensure!(
        choices
            .iter()
            .map(|c| c.target.as_str())
            .collect::<Vec<_>>()
            == slots.iter().map(|s| s.target.as_str()).collect::<Vec<_>>(),
        "persisted route decisions do not cover each permitted cable exactly once"
    );
    for (choice, slot) in choices.iter().zip(&slots) {
        ensure!(
            slot.allowed.contains(&choice.segments),
            "persisted route decision on {} is outside its permitted routes",
            choice.target
        );
        ensure!(
            choice.pinned == slot.pin.is_some()
                && slot.pin.as_ref().is_none_or(|p| *p == choice.segments),
            "persisted route pin on {} differs from the authored RT_ROUTE_SEGMENTS",
            choice.target
        );
        ensure!(
            choice.sources == clause_sources(slot.clauses.iter().copied()),
            "persisted route decision on {} does not cite the authored clause sources that bound it",
            choice.target
        );
        ensure!(
            fabric
                .cable_route_assignments
                .iter()
                .any(|a| a.cable_id == choice.target && a.pathway_segments == choice.segments),
            "persisted route decision on {} differs from the realized route assignment",
            choice.target
        );
    }
    // The selected decision is the recorded canonical optimum: the first
    // feasible candidate with the least selection key: fewest accepted
    // isolation findings, then the least objective rank vector.
    if !choices.is_empty() {
        ensure!(
            canonical.is_some_and(|b| b.routes == *choices),
            "persisted route decision differs from the recorded canonical optimum"
        );
    }
    let selected = choices
        .iter()
        .map(|c| (c.target.as_str(), &c.segments))
        .collect();
    ensure!(
        assess(constraints, &slots, &selected)? == resolution.route_preference_assessments,
        "persisted route preference assessments differ from authored order"
    );
    if let Some(axis) = resolution
        .objectives
        .iter()
        .position(|o| o == "RT_PREFERRED_ROUTE")
    {
        for (idx, candidate) in resolution.candidates.iter().enumerate() {
            if candidate.feasible && !candidate.routes.is_empty() {
                let cand_selected = candidate
                    .routes
                    .iter()
                    .map(|c| (c.target.as_str(), &c.segments))
                    .collect();
                let expected: Vec<u64> = assess(constraints, &slots, &cand_selected)?
                    .into_iter()
                    .map(|a| a.rank)
                    .collect();
                let actual = candidate
                    .objective_ranks
                    .as_ref()
                    .and_then(|ranks| ranks.get(axis));
                ensure!(
                    actual == Some(&expected),
                    "persisted route candidate {idx} objective ranks differ from authored preferences"
                );
            }
        }
    }
    Ok(())
}
