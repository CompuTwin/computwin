//! Explicitly permitted rack-unit placement alternatives as a resolved choice.
//!
//! `RT_ALLOWED_RACK_U` names the hard set of permitted one-based bottom-up
//! start units for one rack-equipment cell. Each complete assignment of the
//! unpinned targets is a candidate in canonical order (targets by canonical
//! path, start units ascending) and is validated by the unchanged native rack
//! capacity and overlap checks. `RT_RACK_U` pins a target; a pin outside the
//! permitted set is a hard conflict. `RT_PREFERRED_RACK_U` only ranks permitted
//! alternatives. This is complete enumeration under the shared resolution
//! budget, not a separate solver, and supplies no world geometry.
use crate::verilog_constraints::ConstraintRejection;
use crate::verilog_route_choice::clause_sources;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{normalized::TermKey, FabricDef};
use fabric_verilog::constraints::{
    ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintSet, ConstraintValue,
    ObjectKind,
};
use std::collections::{BTreeMap, BTreeSet};

/// One selected start unit for a target with permitted alternatives.
/// `pinned` records an authored `RT_RACK_U` inside the permitted set.
/// `sources` are the producer-reported origins of every authored clause that
/// bounded this decision (`RT_ALLOWED_RACK_U` sets and any `RT_RACK_U` pin),
/// sorted and distinct; they are rechecked on source-free reload.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacementChoice {
    pub target: String,
    pub start_u: u64,
    pub pinned: bool,
    pub sources: Vec<ConstraintOrigin>,
}

/// Rank of the selected start unit in one authored `RT_PREFERRED_RACK_U` list.
/// A permitted start absent from the list has rank equal to its length.
/// `sources` are the origins of that one preference clause.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacementPreferenceAssessment {
    pub target: String,
    pub start_u: u64,
    pub rank: u64,
    pub sources: Vec<ConstraintOrigin>,
}

/// What one lowering observed about its placement candidate.
#[derive(Debug, Clone, Default)]
pub(crate) struct PlacementObservation {
    pub choices: Vec<PlacementChoice>,
    pub assessments: Vec<PlacementPreferenceAssessment>,
    pub has_more: bool,
    pub term_ranks: Option<Vec<(Vec<u64>, u128)>>,
    pub total_candidates: Option<Option<usize>>,
}

#[derive(Debug, Clone)]
pub(crate) struct FoldedPlacementPick {
    pub term: fabric_model::normalized::TermKey,
    pub rel_chain: crate::build::Chain,
    pub start_u: u64,
    pub pinned: bool,
    pub full_term: bool,
    pub root_chain: crate::build::Chain,
    pub root_ranges: Vec<Option<(u32, u32)>>,
}

#[derive(Debug, Clone)]
pub(crate) struct PlacementSlot {
    pub term: fabric_model::normalized::TermKey,
    pub rel_chain: crate::build::Chain,
    pub target: String,
    pub root_chain: crate::build::Chain,
    pub root_ranges: Vec<Option<(u32, u32)>>,
    pub full_term: bool,
    pub weight: u128,
    pub allowed: Vec<u64>,
    pub pin: Option<u64>,
    pub preferred: Vec<Vec<u64>>,
}

#[derive(Debug, Clone)]
pub(crate) enum ScopedRackSelection {
    Flat(ConstraintSet),
    Folded {
        representative: ConstraintSet,
        slots: Vec<PlacementSlot>,
    },
}

impl ScopedRackSelection {
    pub(crate) fn representative(&self) -> &ConstraintSet {
        match self {
            Self::Flat(constraints) => constraints,
            Self::Folded { representative, .. } => representative,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum SavedRackConstraints {
    Flat(ConstraintSet),
    Folded {
        constraints: ConstraintSet,
        weights: BTreeMap<String, u128>,
    },
}

impl SavedRackConstraints {
    pub(crate) fn constraints(&self) -> &ConstraintSet {
        match self {
            Self::Flat(constraints) => constraints,
            Self::Folded { constraints, .. } => constraints,
        }
    }

    pub(crate) fn weights(&self) -> Option<&BTreeMap<String, u128>> {
        match self {
            Self::Flat(_) => None,
            Self::Folded { weights, .. } => Some(weights),
        }
    }
}

/// The objective axes the term producer can rank with a rack-unit choice.
pub(crate) fn ranks_rack_choices(objectives: &[String]) -> bool {
    objectives
        .iter()
        .any(|objective| objective == "RT_PREFERRED_RACK_U")
}

/// These are separate objective axes only when each rack start leaves the
/// routed connectors untouched and every authored rack assignment fits.
pub(crate) fn ranks_rack_and_fixed_routes(objectives: &[String]) -> bool {
    objectives.len() == 2
        && objectives.iter().any(|goal| goal == "RT_PREFERRED_RACK_U")
        && objectives.iter().any(|goal| goal == "RT_PREFERRED_ROUTE")
}

mod rack_route;
pub(crate) use rack_route::{
    folded_moving_reach_faces, has_pin_clause_for_owner, moving_reach_faces,
    moving_reach_faces_for_moving, rack_placement_geometry, route_rack_geometry, RouteRackGeometry,
};

type SearchState = (usize, Option<PlacementObservation>);
thread_local! {
    /// The resolver's selected placement candidate for the lowering on this
    /// thread. Absent outside the resolver: candidate zero.
    static PLACEMENT_SEARCH: std::cell::RefCell<Option<SearchState>> =
        const { std::cell::RefCell::new(None) };
}

/// Run one lowering against canonical placement candidate `ordinal`.
pub(crate) fn with_placement_candidate<T>(
    ordinal: usize,
    lower: impl FnOnce() -> T,
) -> (T, Option<PlacementObservation>) {
    struct Restore(Option<SearchState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            PLACEMENT_SEARCH.with(|search| *search.borrow_mut() = previous);
        }
    }
    let _restore = Restore(PLACEMENT_SEARCH.with(|search| search.replace(Some((ordinal, None)))));
    let value = lower();
    let observation = PLACEMENT_SEARCH.with(|search| {
        search
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.1.take())
    });
    (value, observation)
}

/// The choices the placement selection of this thread's candidate recorded (after `select` ran);
/// empty outside the resolver and when no target has alternatives.
pub(crate) fn observed_choices() -> Vec<PlacementChoice> {
    PLACEMENT_SEARCH.with(|search| {
        search
            .borrow()
            .as_ref()
            .and_then(|state| state.1.as_ref())
            .map(|observation| observation.choices.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn rack_unit_input(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::RackU
            | ConstraintProperty::AllowedRackU
            | ConstraintProperty::PreferredRackU
    )
}

fn rack_member_names(
    structure: &dyn crate::build::wiring::Structure,
    arena: &crate::build::set_nodes::SetArena,
    set: &crate::build::set_nodes::RelSet,
) -> Result<Vec<String>> {
    ensure!(
        set.kind == ObjectKind::Cell,
        "rack-unit selector must name cells"
    );
    let mut members = Vec::new();
    arena.members(&set.digest, &mut members);
    members
        .into_iter()
        .map(|(chain, tail)| {
            ensure!(
                tail.is_none() && !chain.is_empty(),
                "rack-unit selector must name a placed cell"
            );
            Ok(crate::build::constraints::render_chain_in(
                structure, &chain,
            ))
        })
        .collect()
}

/// Recover the solver inputs from the captured authoring declarations. Each
/// selected target has its own solver slot, even if it shares a definition.
pub(crate) fn saved_selector_constraints(
    capture: &crate::build::scoped::evaluation_capture::Capture,
    model: &fabric_model::normalized::Model,
) -> Result<ConstraintSet> {
    use fabric_verilog::constraints::ClauseTarget;
    let (root, blocks) = capture
        .choice_blocks(model, rack_unit_input, "rack-unit")?
        .context("missing captured rack-unit declarations")?;
    let (inventory, slots) = crate::build::set_nodes::saved_cell_inventory(model)?;
    let mut arena = crate::build::set_nodes::SetArena::default();
    let mut placed = Vec::new();
    let mut saw_selector = false;
    for (term, clause) in blocks {
        let absolute = term == model.root && matches!(clause.target, ClauseTarget::Set(_));
        let targets = match &clause.target {
            ClauseTarget::Name(name) => vec![name.clone()],
            ClauseTarget::Set(selector) => {
                let author = model.terms[&term].variant_of.unwrap_or(term);
                ensure!(
                    selector.scope == author.0 && selector.kind == ObjectKind::Cell,
                    "saved rack-unit selector names a different declaring scope or object"
                );
                saw_selector = true;
                let set = arena
                    .add_ref(&inventory, selector, u64::MAX, &slots)?
                    .context("empty saved rack-unit selector")?;
                rack_member_names(model, &arena, &set)?
            }
        };
        let mut named = clause;
        for n in 0..model.placement_counts[&term] {
            let owner = if model.terms[&term].variant_of.is_some() {
                model.variant_path_at(term, n)?
            } else {
                model.nth_free_path(term, n)?
            }
            .context("missing placement for saved rack-unit choice")?;
            for target in &targets {
                named.target = ClauseTarget::Name(target.clone());
                placed.push(if absolute {
                    named.as_obligation()?
                } else {
                    crate::constraint_blocks::placed_obligation(&named, &owner)?
                });
            }
        }
    }
    ensure!(
        saw_selector,
        "saved rack-unit search lacks its captured cell selector"
    );
    rack_selection(root, placed)
}

fn rack_selection(
    root: &ConstraintSet,
    placed: Vec<ConstraintObligation>,
) -> Result<ConstraintSet> {
    let named = root
        .obligations
        .iter()
        .filter(|clause| rack_unit_input(clause.property))
        .cloned()
        .collect();
    let mut selection = root.clone();
    selection.obligations =
        crate::constraint_blocks::merge_placed_obligations(root, named, placed)?;
    Ok(selection)
}

/// Resolve the owners of named rack obligations from the module hierarchy. Each placed
/// choice owns one solver slot even when different parent types reuse its definition.
pub(crate) fn scoped_choice_constraints(
    cx: &crate::build::BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<Option<ConstraintSet>> {
    use crate::build::{constraints::render_chain, Chain, LocalCell};
    use fabric_model::normalized::TermKey;
    use fabric_verilog::constraints::ConstraintProperty as P;

    let mut properties = evaluated
        .root
        .obligations
        .iter()
        .map(|clause| clause.property)
        .chain(
            evaluated
                .scoped
                .iter()
                .map(|clause| clause.obligation.property),
        );
    let is_choice = |property| matches!(property, P::AllowedRackU | P::PreferredRackU);
    if !properties.any(is_choice) {
        return Ok(None);
    }
    let ids = cx.ids();
    let mut scopes = Vec::new();
    for (ordinal, clause) in evaluated.scoped.iter().enumerate() {
        if !rack_unit_input(clause.obligation.property) {
            continue;
        }
        if !clause.value_sets.is_empty() {
            return Ok(None);
        }
        let term = TermKey(clause.term);
        match &clause.obligation.target {
            fabric_verilog::constraints::ClauseTarget::Name(_) => {
                scopes.push((term, clause.obligation.clone(), false))
            }
            fabric_verilog::constraints::ClauseTarget::Set(selector) => {
                if selector.kind != ObjectKind::Cell || selector.scope != clause.term {
                    return Ok(None);
                }
                let sets =
                    cx.get::<crate::build::scoped::ScopedSets>(crate::build::constraints::Whole)?;
                let set = sets.clauses[ordinal]
                    .target
                    .as_ref()
                    .context("missing rack choice selector set")?;
                for name in rack_member_names(cx, &sets.arena(), set)? {
                    let mut named = clause.obligation.clone();
                    named.target = fabric_verilog::constraints::ClauseTarget::Name(name);
                    scopes.push((term, named, term == ids.root()));
                }
            }
        }
    }
    let mut parents = BTreeMap::<TermKey, Vec<(TermKey, LocalCell)>>::new();
    for parent in ids.keys().filter(|&term| ids.block(term).placements != 0) {
        for index in 0..ids.block(parent).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(parent, cell);
            parents.entry(child).or_default().push((parent, cell));
        }
    }
    // Follow only edges that lead to a requested choice. Distinct placements own distinct
    // solver slots even when one definition is instantiated by several parent types.
    let mut owner_chains = BTreeMap::<TermKey, Vec<Chain>>::new();
    for term in scopes.iter().map(|(term, _, _)| *term) {
        if owner_chains.contains_key(&term) {
            continue;
        }
        let mut chains = Vec::new();
        let mut pending = vec![(term, Vec::new())];
        while let Some((child, path)) = pending.pop() {
            if child == ids.root() {
                chains.push(path.into_iter().rev().collect::<Chain>());
                continue;
            }
            for &(parent, cell) in parents
                .get(&child)
                .context("rack choice scope has no parent")?
            {
                let mut prefix = path.clone();
                prefix.push((parent, cell));
                pending.push((parent, prefix));
            }
        }
        anyhow::ensure!(
            chains.len() as u128 == ids.block(term).placements,
            "rack choice scope count differs from its structural placement count"
        );
        chains.sort_unstable();
        owner_chains.insert(term, chains);
    }
    let mut placed = Vec::new();
    for (term, clause, absolute) in scopes {
        if absolute {
            // A design-wide query is represented as a set on the top term.
            // Its obligation keeps the design scope and original identity.
            placed.push(clause.as_obligation()?);
            continue;
        }
        for chain in &owner_chains[&term] {
            placed.push(crate::constraint_blocks::placed_obligation(
                &clause,
                &render_chain(ids, chain),
            )?);
        }
    }
    rack_selection(&evaluated.root, placed).map(Some)
}

/// Strict positive canonical decimal; no sign, leading zero or whitespace.
fn start_unit(text: &str) -> Result<u64> {
    ensure!(
        !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0'),
        "rack start unit {text:?} must be a positive canonical decimal integer"
    );
    text.parse()
        .with_context(|| format!("rack start unit {text} exceeds the supported range"))
}

struct Slot<'a> {
    target: String,
    allowed: BTreeSet<u64>,
    pin: Option<u64>,
    clauses: Vec<&'a ConstraintObligation>,
}
impl Slot<'_> {
    /// Canonical alternatives; a pin fixes the slot to its authored value.
    fn domain(&self) -> Vec<u64> {
        match self.pin {
            Some(pin) => vec![pin],
            None => self.allowed.iter().copied().collect(),
        }
    }
}

fn slots(constraints: &ConstraintSet) -> Result<Vec<Slot<'_>>> {
    let mut slots = BTreeMap::<String, Slot>::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::AllowedRackU {
            continue;
        }
        (|| -> Result<()> {
            ensure!(
                clause.kind == ObjectKind::Cell,
                "permitted rack units require a cell"
            );
            let ConstraintValue::Alternatives(values) = &clause.value else {
                bail!("permitted rack units require a set of start units")
            };
            ensure!(
                !values.is_empty(),
                "permitted rack-unit set must be nonempty"
            );
            let set = values
                .iter()
                .map(|v| start_unit(v))
                .collect::<Result<BTreeSet<_>>>()?;
            ensure!(set.len() == values.len(), "duplicate permitted rack unit");
            let slot = slots.entry(clause.target.clone()).or_insert_with(|| Slot {
                target: clause.target.clone(),
                allowed: set.clone(),
                pin: None,
                clauses: Vec::new(),
            });
            // Distinct authored sets intersect; the frontend already rejects
            // differing exact assignments, so this is normally idempotent.
            slot.allowed = slot.allowed.intersection(&set).copied().collect();
            slot.clauses.push(clause);
            Ok(())
        })()
        .with_context(|| {
            format!(
                "{}: {} on {}",
                clause.source_description(),
                clause.property.name(),
                clause.target
            )
        })?;
    }
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::RackU {
            continue;
        }
        if let Some(slot) = slots.get_mut(&clause.target) {
            let ConstraintValue::Unsigned(start) = clause.value else {
                bail!("rack start must be an integer");
            };
            ensure!(
                slot.pin.is_none_or(|old| old == start),
                "conflicting placements on {}",
                clause.target
            );
            slot.pin = Some(start);
            slot.clauses.push(clause);
        }
    }
    Ok(slots.into_values().collect())
}

fn assess(
    constraints: &ConstraintSet,
    slots: &[Slot],
    selected: &BTreeMap<&str, u64>,
) -> Result<Vec<PlacementPreferenceAssessment>> {
    let mut assessments = Vec::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::PreferredRackU {
            continue;
        }
        let assessment = (|| -> Result<PlacementPreferenceAssessment> {
            ensure!(
                clause.kind == ObjectKind::Cell,
                "rack-unit preference requires a cell"
            );
            let slot = slots.iter().find(|s| s.target == clause.target).context(
                "rack-unit preference requires RT_ALLOWED_RACK_U permitted alternatives, \
                     not a fixed or unconstrained placement",
            )?;
            let ConstraintValue::Alternatives(order) = &clause.value else {
                bail!("rack-unit preference requires ordered start units")
            };
            ensure!(!order.is_empty(), "rack-unit preference must be nonempty");
            let order = order
                .iter()
                .map(|v| start_unit(v))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                order.iter().collect::<BTreeSet<_>>().len() == order.len(),
                "rack-unit preference alternatives must be distinct"
            );
            for start in &order {
                ensure!(
                    slot.allowed.contains(start),
                    "preferred rack unit {start} is outside the permitted set on {}",
                    clause.target
                );
            }
            let start_u = selected[clause.target.as_str()];
            let rank = order
                .iter()
                .position(|v| *v == start_u)
                .unwrap_or(order.len());
            Ok(PlacementPreferenceAssessment {
                target: clause.target.clone(),
                start_u,
                rank: u64::try_from(rank)?,
                sources: clause_sources([clause]),
            })
        })()
        .with_context(|| {
            format!(
                "{}: {} on {}",
                clause.source_description(),
                clause.property.name(),
                clause.target
            )
        })?;
        assessments.push(assessment);
    }
    assessments.sort_by(|a, b| a.target.cmp(&b.target));
    Ok(assessments)
}

/// Decode the current candidate, record the observation for the resolver and
/// return the selected start unit of every target with permitted alternatives.
/// Input errors are design errors; a pin outside the permitted set, or an empty
/// permitted intersection, rejects the candidate as a hard conflict.
pub(crate) fn select(constraints: &ConstraintSet) -> Result<BTreeMap<String, u64>> {
    let slots = slots(constraints)?;
    let ordinal = PLACEMENT_SEARCH
        .with(|search| search.borrow().as_ref().map(|state| state.0))
        .unwrap_or(0);
    let (observation, _) = candidate(&slots, constraints, ordinal)?;
    let selected = observation
        .choices
        .iter()
        .filter(|choice| !choice.pinned)
        .map(|choice| (choice.target.clone(), choice.start_u))
        .collect();
    PLACEMENT_SEARCH.with(|search| {
        if let Some(state) = search.borrow_mut().as_mut() {
            state.1 = Some(observation);
        }
    });
    for slot in &slots {
        let rejection = if slot.allowed.is_empty() {
            Some(format!(
                "permitted rack units on {} have an empty intersection",
                slot.target
            ))
        } else {
            slot.pin
                .filter(|pin| !slot.allowed.contains(pin))
                .map(|pin| {
                    format!(
                        "RT_RACK_U {pin} on {} is outside its permitted rack units",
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

/// Canonical authored rack context for a saved candidate. This is the exact
/// same interpretation used by the selection loop.
pub(crate) fn saved_candidate(
    constraints: &ConstraintSet,
    ordinal: usize,
) -> Result<(PlacementObservation, usize)> {
    candidate(&slots(constraints)?, constraints, ordinal)
}

fn candidate(
    slots: &[Slot<'_>],
    constraints: &ConstraintSet,
    ordinal: usize,
) -> Result<(PlacementObservation, usize)> {
    let domains: Vec<Vec<u64>> = slots.iter().map(Slot::domain).collect();
    // Mixed-radix decoding, last target least significant: canonical
    // lexicographic order over (target, ascending start unit).
    let count = domains
        .iter()
        .try_fold(1usize, |count, d| count.checked_mul(d.len().max(1)))
        .ok_or_else(|| {
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(
                "placement candidate cardinality overflow".into(),
            )
        })?;
    ensure!(
        ordinal < count,
        "placement candidate {ordinal} does not exist"
    );
    let mut rest = ordinal;
    let mut picks = vec![None; slots.len()];
    for (index, domain) in domains.iter().enumerate().rev() {
        if domain.is_empty() {
            continue;
        }
        picks[index] = Some(domain[rest % domain.len()]);
        rest /= domain.len();
    }
    let selected: BTreeMap<&str, u64> = slots
        .iter()
        .zip(&picks)
        .filter_map(|(slot, pick)| pick.map(|start| (slot.target.as_str(), start)))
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
            pick.map(|start_u| PlacementChoice {
                target: slot.target.clone(),
                start_u,
                pinned: slot.pin.is_some(),
                sources: clause_sources(slot.clauses.iter().copied()),
            })
        })
        .collect();
    Ok((
        PlacementObservation {
            choices,
            assessments,
            has_more: ordinal + 1 < count,
            term_ranks: None,
            total_candidates: Some(Some(count)),
        },
        count,
    ))
}

/// Source-free recheck of a realized permitted placement: every unpinned
/// target with permitted alternatives occupies a member of its permitted set.
/// Returns those targets and starts; capacity/overlap are rechecked by caller.
pub(crate) fn realized(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<Vec<(String, u64)>> {
    let mut result = Vec::new();
    for slot in slots(constraints)? {
        ensure!(
            !slot.allowed.is_empty(),
            "persisted placement has an empty permitted rack-unit set on {}",
            slot.target
        );
        if let Some(pin) = slot.pin {
            ensure!(
                slot.allowed.contains(&pin),
                "persisted RT_RACK_U on {} is outside its permitted rack units",
                slot.target
            );
            continue;
        }
        let placement = fabric
            .device_rack_placements
            .get(&slot.target)
            .with_context(|| format!("persisted permitted placement missing at {}", slot.target))?;
        let start = u64::from(placement.start_u);
        ensure!(
            slot.allowed.contains(&start),
            "persisted placement U{start} on {} is outside its permitted rack units",
            slot.target
        );
        result.push((slot.target, start));
    }
    Ok(result)
}

pub(crate) fn validate_saved_starts(
    resolution: &crate::verilog_resolution::ResolutionEvidence,
    constraints: &ConstraintSet,
    canonical: Option<&crate::verilog_resolution::CandidateOutcome>,
    start_at: impl Fn(&str) -> Result<Option<u64>>,
) -> Result<()> {
    let slots = slots(constraints)?;
    let choices = &resolution.selected_placements;
    ensure!(
        choices
            .iter()
            .map(|c| c.target.as_str())
            .collect::<Vec<_>>()
            == slots.iter().map(|s| s.target.as_str()).collect::<Vec<_>>(),
        "persisted placement decisions do not cover each permitted target exactly once"
    );
    for (choice, slot) in choices.iter().zip(&slots) {
        ensure!(
            slot.allowed.contains(&choice.start_u),
            "persisted placement decision on {} is outside its permitted rack units",
            choice.target
        );
        ensure!(
            choice.pinned == slot.pin.is_some() && slot.pin.is_none_or(|p| p == choice.start_u),
            "persisted placement pin on {} differs from the authored RT_RACK_U",
            choice.target
        );
        ensure!(
            choice.sources == clause_sources(slot.clauses.iter().copied()),
            "persisted placement decision on {} does not cite the authored clause sources that bound it",
            choice.target
        );
        ensure!(
            start_at(&choice.target)? == Some(choice.start_u),
            "persisted placement decision on {} differs from the realized rack placement",
            choice.target
        );
    }
    // The selected decision is the recorded canonical optimum: the first
    // feasible candidate with the least selection key: fewest accepted
    // isolation findings, then the least objective rank vector.
    if !choices.is_empty() {
        ensure!(
            canonical.is_some_and(|candidate| candidate.placements == *choices),
            "persisted placement decision differs from the recorded canonical optimum"
        );
    }
    let selected = choices
        .iter()
        .map(|c| (c.target.as_str(), c.start_u))
        .collect();
    ensure!(
        assess(constraints, &slots, &selected)? == resolution.placement_preference_assessments,
        "persisted placement preference assessments differ from authored order"
    );
    Ok(())
}

#[derive(Clone)]
pub(crate) struct FoldTarget {
    pub chain: Vec<crate::build::LocalCell>,
    pub scope_depth: usize,
}

impl FoldTarget {
    fn mark_below(
        &self,
        structure: &dyn crate::build::wiring::Structure,
        prefix: &[crate::build::LocalCell],
    ) -> Option<u32> {
        if prefix.len() < self.scope_depth {
            return None;
        }
        let mark = self.chain.get(prefix.len())?.0;
        let mut parent = structure.root();
        for (level, (&placed, &target)) in prefix.iter().zip(&self.chain).enumerate() {
            if level >= self.scope_depth && placed != target {
                return None;
            }
            let child = structure.child(parent, placed);
            if level < self.scope_depth && child != structure.child(parent, target) {
                return None;
            }
            parent = child;
        }
        Some(mark)
    }
}

pub(crate) fn structure_runs(
    structure: &dyn crate::build::wiring::Structure,
    cache: &mut std::collections::HashMap<TermKey, Vec<(TermKey, fabric_model::variants::CellRun)>>,
    term: TermKey,
) -> Vec<(TermKey, fabric_model::variants::CellRun)> {
    if let Some(runs) = cache.get(&term) {
        return runs.clone();
    }
    let mut runs: Vec<(TermKey, fabric_model::variants::CellRun)> = Vec::new();
    for i in 0..structure.cell_count(term) {
        let cell = crate::build::LocalCell(i as u32);
        let child = structure.child(term, cell);
        match runs.last_mut() {
            Some((last_child, run)) if *last_child == child && run.end == cell.0 => {
                run.end += 1;
            }
            _ => runs.push((
                child,
                fabric_model::variants::CellRun {
                    start: cell.0,
                    end: cell.0 + 1,
                },
            )),
        }
    }
    cache.insert(term, runs.clone());
    runs
}

pub(crate) fn structure_count_in(
    structure: &dyn crate::build::wiring::Structure,
    runs_cache: &mut std::collections::HashMap<
        TermKey,
        Vec<(TermKey, fabric_model::variants::CellRun)>,
    >,
    memo: &mut std::collections::HashMap<(TermKey, TermKey), u128>,
    term: TermKey,
    target: TermKey,
) -> u128 {
    if term == target {
        return 1;
    }
    if let Some(&count) = memo.get(&(term, target)) {
        return count;
    }
    let runs = structure_runs(structure, runs_cache, term);
    let mut total = 0u128;
    for (child, run) in runs {
        let below = structure_count_in(structure, runs_cache, memo, child, target);
        if below > 0 {
            total += below * u128::from(run.end - run.start);
        }
    }
    memo.insert((term, target), total);
    total
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn structure_representatives(
    structure: &dyn crate::build::wiring::Structure,
    runs_cache: &mut std::collections::HashMap<
        TermKey,
        Vec<(TermKey, fabric_model::variants::CellRun)>,
    >,
    memo: &mut std::collections::HashMap<(TermKey, TermKey), u128>,
    term: TermKey,
    target: TermKey,
    chain: &mut Vec<crate::build::LocalCell>,
    weight: u128,
    out: &mut Vec<(Vec<crate::build::LocalCell>, u128)>,
) {
    if term == target {
        out.push((chain.clone(), weight));
        return;
    }
    let runs = structure_runs(structure, runs_cache, term);
    let mut per_child: BTreeMap<TermKey, (crate::build::LocalCell, u128)> = BTreeMap::new();
    for (child, run) in runs {
        let len = u128::from(run.end - run.start);
        per_child
            .entry(child)
            .and_modify(|(_, count)| *count += len)
            .or_insert((crate::build::LocalCell(run.start), len));
    }
    for (child, (first, count)) in per_child {
        if structure_count_in(structure, runs_cache, memo, child, target) == 0 {
            continue;
        }
        chain.push(first);
        structure_representatives(
            structure,
            runs_cache,
            memo,
            child,
            target,
            chain,
            weight * count,
            out,
        );
        chain.pop();
    }
}

fn cut_run_at_marks(run: fabric_model::variants::CellRun, marks: &[u32]) -> Vec<(u32, u32)> {
    if run.is_empty() {
        return Vec::new();
    }
    let mut cuts: Vec<u32> = marks
        .iter()
        .copied()
        .filter(|&m| run.start <= m && m < run.end)
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    let mut cur = run.start;
    for m in cuts {
        if cur < m {
            out.push((cur, m));
        }
        out.push((m, m + 1));
        cur = m + 1;
    }
    if cur < run.end {
        out.push((cur, run.end));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn rack_split_class(
    structure: &dyn crate::build::wiring::Structure,
    runs_cache: &mut std::collections::HashMap<
        TermKey,
        Vec<(TermKey, fabric_model::variants::CellRun)>,
    >,
    term: TermKey,
    key: &[TermKey],
    chain: &mut Vec<crate::build::LocalCell>,
    weight: u128,
    named: &[FoldTarget],
    ranges: &mut Vec<(u32, u32)>,
    out: &mut Vec<(Vec<crate::build::LocalCell>, u128, Vec<(u32, u32)>)>,
) {
    let Some((&next, rest)) = key.split_first() else {
        out.push((chain.clone(), weight, ranges.clone()));
        return;
    };
    let marks: Vec<u32> = named
        .iter()
        .filter_map(|target| target.mark_below(structure, chain))
        .collect();
    for (child, run) in structure_runs(structure, runs_cache, term) {
        if child != next {
            continue;
        }
        for (start, end) in cut_run_at_marks(run, &marks) {
            let first = crate::build::LocalCell(start);
            chain.push(first);
            ranges.push((start, end));
            let cells = u128::from(end - start);
            rack_split_class(
                structure,
                runs_cache,
                child,
                rest,
                chain,
                weight * cells,
                named,
                ranges,
                out,
            );
            ranges.pop();
            chain.pop();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rack_walk_set(
    structure: &dyn crate::build::wiring::Structure,
    arena: &crate::build::set_nodes::SetArena,
    digest: &str,
    chain: &mut Vec<crate::build::LocalCell>,
    named: &[FoldTarget],
    ranges: &mut Vec<(u32, u32)>,
    out: &mut Vec<(Vec<crate::build::LocalCell>, Vec<(u32, u32)>)>,
) -> Result<()> {
    let view = arena.view(digest);
    ensure!(
        view.tails.is_empty(),
        "rack-unit selector must name a placed cell"
    );
    if view.own {
        ensure!(
            !chain.is_empty(),
            "rack-unit selector must name a placed cell"
        );
        out.push((chain.clone(), ranges.clone()));
    }
    let marks: Vec<u32> = named
        .iter()
        .filter_map(|target| target.mark_below(structure, chain))
        .collect();
    for (run, below) in &view.runs {
        for (start, end) in cut_run_at_marks(*run, &marks) {
            chain.push(crate::build::LocalCell(start));
            ranges.push((start, end));
            rack_walk_set(structure, arena, below, chain, named, ranges, out)?;
            ranges.pop();
            chain.pop();
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct BoxSlotData {
    allowed_clauses: Vec<ConstraintObligation>,
    pin_clauses: Vec<ConstraintObligation>,
    pref_clauses: Vec<ConstraintObligation>,
    owner_term: Option<TermKey>,
    rel_chain: crate::build::Chain,
    touched_by_set: bool,
}

impl BoxSlotData {
    fn merge_with(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        merged
            .allowed_clauses
            .extend(other.allowed_clauses.iter().cloned());
        merged.pin_clauses.extend(other.pin_clauses.iter().cloned());
        merged
            .pref_clauses
            .extend(other.pref_clauses.iter().cloned());
        if merged.owner_term.is_none() {
            merged.owner_term = other.owner_term;
            merged.rel_chain = other.rel_chain.clone();
        }
        merged.touched_by_set |= other.touched_by_set;
        merged
    }
}

fn subtract_and_intersect(
    a: &[(u32, u32)],
    b: &[(u32, u32)],
) -> (Vec<Vec<(u32, u32)>>, Option<Vec<(u32, u32)>>) {
    let depth = a.len();
    let mut inter = Vec::with_capacity(depth);
    for d in 0..depth {
        let s = a[d].0.max(b[d].0);
        let e = a[d].1.min(b[d].1);
        if s >= e {
            return (vec![a.to_vec()], None);
        }
        inter.push((s, e));
    }
    let mut diff = Vec::new();
    let mut prefix = a.to_vec();
    for d in 0..depth {
        if a[d].0 < inter[d].0 {
            let mut piece = prefix.clone();
            piece[d] = (a[d].0, inter[d].0);
            diff.push(piece);
        }
        if inter[d].1 < a[d].1 {
            let mut piece = prefix.clone();
            piece[d] = (inter[d].1, a[d].1);
            diff.push(piece);
        }
        prefix[d] = inter[d];
    }
    (diff, Some(inter))
}

fn insert_box_entry(
    entries: &mut Vec<(Vec<(u32, u32)>, BoxSlotData)>,
    new_box: Vec<(u32, u32)>,
    new_data: BoxSlotData,
) {
    let mut next_entries = Vec::with_capacity(entries.len() + 1);
    let mut rem_boxes = vec![new_box];
    for (cur_box, cur_data) in entries.drain(..) {
        let mut cur_pieces = vec![cur_box];
        let mut next_rem = Vec::new();
        for rem in rem_boxes {
            let mut next_cur_pieces = Vec::new();
            let mut rem_sub = vec![rem];
            for cp in cur_pieces {
                let mut next_rem_sub = Vec::new();
                for rp in rem_sub {
                    let (cp_minus_rp, inter) = subtract_and_intersect(&cp, &rp);
                    if let Some(inter_box) = inter {
                        let (rp_minus_cp, _) = subtract_and_intersect(&rp, &cp);
                        next_entries.push((inter_box, cur_data.merge_with(&new_data)));
                        next_cur_pieces.extend(cp_minus_rp);
                        next_rem_sub.extend(rp_minus_cp);
                    } else {
                        next_cur_pieces.push(cp.clone());
                        next_rem_sub.push(rp);
                    }
                }
                rem_sub = next_rem_sub;
            }
            cur_pieces = next_cur_pieces;
            next_rem.extend(rem_sub);
        }
        for cp in cur_pieces {
            next_entries.push((cp, cur_data.clone()));
        }
        rem_boxes = next_rem;
    }
    for rem in rem_boxes {
        next_entries.push((rem, new_data.clone()));
    }
    *entries = next_entries;
}

fn collect_folded_slots(
    structure: &dyn crate::build::wiring::Structure,
    root_obligations: &[ConstraintObligation],
    scoped_clauses: &[(
        TermKey,
        &ConstraintObligation,
        Option<&crate::build::set_nodes::RelSet>,
    )],
    arena: &crate::build::set_nodes::SetArena,
    resolve_fn: &mut dyn FnMut(
        TermKey,
        &str,
    ) -> Result<Option<crate::build::constraints::Resolved>>,
) -> Result<Option<(ConstraintSet, Vec<PlacementSlot>)>> {
    let root = structure.root();
    let mut all_clauses: Vec<(
        TermKey,
        ConstraintObligation,
        Option<&crate::build::set_nodes::RelSet>,
    )> = Vec::new();
    for clause in root_obligations {
        if rack_unit_input(clause.property) {
            all_clauses.push((root, clause.clone(), None));
        }
    }
    for &(owner, clause, maybe_set) in scoped_clauses {
        if !rack_unit_input(clause.property) {
            continue;
        }
        if maybe_set.is_none() && owner == root && root_obligations.contains(clause) {
            continue;
        }
        all_clauses.push((owner, clause.clone(), maybe_set));
    }
    if !all_clauses.iter().any(|(_, c, _)| {
        matches!(
            c.property,
            ConstraintProperty::AllowedRackU | ConstraintProperty::PreferredRackU
        )
    }) {
        return Ok(None);
    }

    let mut runs_cache = std::collections::HashMap::new();
    let mut memo = std::collections::HashMap::new();

    let mut named_targets = Vec::new();
    let mut resolved_named: Vec<Option<crate::build::Chain>> =
        Vec::with_capacity(all_clauses.len());
    for (owner, clause, maybe_set) in &all_clauses {
        if maybe_set.is_some() {
            resolved_named.push(None);
            continue;
        }
        let owner_count = structure_count_in(structure, &mut runs_cache, &mut memo, root, *owner);
        if owner_count == 0 {
            resolved_named.push(None);
            continue;
        }
        let Some(resolved) = resolve_fn(*owner, &clause.target)? else {
            bail!(
                "{}: {} on {} could not be resolved",
                clause.source_description(),
                clause.property.name(),
                clause.target
            );
        };
        ensure!(
            resolved.tail.is_empty(),
            "{}: {} on {} must name a cell",
            clause.source_description(),
            clause.property.name(),
            clause.target
        );
        if *owner == root {
            named_targets.push(FoldTarget {
                chain: resolved.chain.iter().map(|&(_, c)| c).collect(),
                scope_depth: 0,
            });
        } else {
            let mut reps = Vec::new();
            structure_representatives(
                structure,
                &mut runs_cache,
                &mut memo,
                root,
                *owner,
                &mut Vec::new(),
                1,
                &mut reps,
            );
            for (rep_cells, _) in reps {
                let mut full = rep_cells.clone();
                full.extend(resolved.chain.iter().map(|&(_, c)| c));
                named_targets.push(FoldTarget {
                    chain: full,
                    scope_depth: rep_cells.len(),
                });
            }
        }
        resolved_named.push(Some(resolved.chain));
    }

    let mut owner_split_cache: BTreeMap<
        TermKey,
        Vec<(Vec<crate::build::LocalCell>, u128, Vec<(u32, u32)>)>,
    > = BTreeMap::new();
    let mut split_owner =
        |owner: TermKey| -> Vec<(Vec<crate::build::LocalCell>, u128, Vec<(u32, u32)>)> {
            if let Some(cached) = owner_split_cache.get(&owner) {
                return cached.clone();
            }
            let result = if owner == root {
                vec![(Vec::new(), 1u128, Vec::new())]
            } else {
                let mut reps = Vec::new();
                structure_representatives(
                    structure,
                    &mut runs_cache,
                    &mut memo,
                    root,
                    owner,
                    &mut Vec::new(),
                    1,
                    &mut reps,
                );
                let mut split = Vec::new();
                for (rep_cells, _) in reps {
                    let mut key_terms = Vec::with_capacity(rep_cells.len());
                    let mut cur = root;
                    for &cell in &rep_cells {
                        cur = structure.child(cur, cell);
                        key_terms.push(cur);
                    }
                    rack_split_class(
                        structure,
                        &mut runs_cache,
                        root,
                        &key_terms,
                        &mut Vec::new(),
                        1,
                        &named_targets,
                        &mut Vec::new(),
                        &mut split,
                    );
                }
                split
            };
            owner_split_cache.insert(owner, result.clone());
            result
        };

    let mut groups: BTreeMap<Vec<TermKey>, Vec<(Vec<(u32, u32)>, BoxSlotData)>> = BTreeMap::new();

    for ((owner, clause, maybe_set), maybe_rel) in all_clauses.into_iter().zip(resolved_named) {
        let owners = split_owner(owner);
        if owners.is_empty() {
            continue;
        }
        let base_data = {
            let mut data = BoxSlotData {
                owner_term: Some(owner),
                rel_chain: maybe_rel.clone().unwrap_or_default(),
                touched_by_set: maybe_set.is_some(),
                ..BoxSlotData::default()
            };
            match clause.property {
                ConstraintProperty::AllowedRackU => data.allowed_clauses.push(clause.clone()),
                ConstraintProperty::RackU => data.pin_clauses.push(clause.clone()),
                ConstraintProperty::PreferredRackU => data.pref_clauses.push(clause.clone()),
                _ => {}
            }
            data
        };

        if let Some(set) = maybe_set {
            ensure!(
                set.kind == ObjectKind::Cell,
                "rack-unit selector must name cells"
            );
            for (owner_cells, _, owner_ranges) in owners {
                let mut members = Vec::new();
                rack_walk_set(
                    structure,
                    arena,
                    &set.digest,
                    &mut owner_cells.clone(),
                    &named_targets,
                    &mut owner_ranges.clone(),
                    &mut members,
                )?;
                for (full_cells, full_ranges) in members {
                    let mut term_seq = Vec::with_capacity(full_cells.len());
                    let mut cur = root;
                    for &cell in &full_cells {
                        cur = structure.child(cur, cell);
                        term_seq.push(cur);
                    }
                    let mut member_data = base_data.clone();
                    if owner != root {
                        let mut cur_rel = owner;
                        let mut rel = Vec::new();
                        for &cell in &full_cells[owner_cells.len()..] {
                            rel.push((cur_rel, cell));
                            cur_rel = structure.child(cur_rel, cell);
                        }
                        member_data.rel_chain = rel;
                    }
                    insert_box_entry(
                        groups.entry(term_seq).or_default(),
                        full_ranges,
                        member_data,
                    );
                }
            }
        } else if let Some(rel_chain) = maybe_rel {
            for (owner_cells, _, owner_ranges) in owners {
                let mut full_cells = owner_cells;
                let mut full_ranges = owner_ranges;
                for &(_, cell) in &rel_chain {
                    full_cells.push(cell);
                    full_ranges.push(Some((cell.0, cell.0 + 1)).unwrap());
                }
                if full_cells.is_empty() {
                    continue;
                }
                let mut term_seq = Vec::with_capacity(full_cells.len());
                let mut cur = root;
                for &cell in &full_cells {
                    cur = structure.child(cur, cell);
                    term_seq.push(cur);
                }
                insert_box_entry(
                    groups.entry(term_seq).or_default(),
                    full_ranges,
                    base_data.clone(),
                );
            }
        }
    }

    let mut raw_slots: Vec<PlacementSlot> = Vec::new();
    let mut rep_obligations: Vec<ConstraintObligation> = Vec::new();

    for (_term_seq, boxes) in groups {
        for (box_ranges, data) in boxes {
            if data.allowed_clauses.is_empty() {
                if let Some(pref) = data.pref_clauses.first() {
                    return Err(anyhow::anyhow!(
                        "rack-unit preference requires RT_ALLOWED_RACK_U permitted alternatives, \
                         not a fixed or unconstrained placement"
                    ))
                    .with_context(|| {
                        format!(
                            "{}: {} on {}",
                            pref.source_description(),
                            pref.property.name(),
                            pref.target
                        )
                    });
                }
                continue;
            }

            let mut root_chain = Vec::with_capacity(box_ranges.len());
            let mut cur = root;
            for &(s, _) in &box_ranges {
                let cell = crate::build::LocalCell(s);
                root_chain.push((cur, cell));
                cur = structure.child(cur, cell);
            }
            let root_ranges: Vec<Option<(u32, u32)>> =
                box_ranges.iter().map(|&r| Some(r)).collect();
            let weight = box_ranges.iter().try_fold(1u128, |acc, &(s, e)| {
                acc.checked_mul(u128::from(e - s))
                    .context("folded placement weight overflow")
            })?;
            let target = crate::build::constraints::render_chain_in(structure, &root_chain);

            let mut allowed_opt: Option<BTreeSet<u64>> = None;
            for clause in &data.allowed_clauses {
                let set = (|| -> Result<BTreeSet<u64>> {
                    ensure!(
                        clause.kind == ObjectKind::Cell,
                        "permitted rack units require a cell"
                    );
                    let ConstraintValue::Alternatives(values) = &clause.value else {
                        bail!("permitted rack units require a set of start units")
                    };
                    ensure!(
                        !values.is_empty(),
                        "permitted rack-unit set must be nonempty"
                    );
                    let set = values
                        .iter()
                        .map(|v| start_unit(v))
                        .collect::<Result<BTreeSet<_>>>()?;
                    ensure!(set.len() == values.len(), "duplicate permitted rack unit");
                    Ok(set)
                })()
                .with_context(|| {
                    format!(
                        "{}: {} on {}",
                        clause.source_description(),
                        clause.property.name(),
                        clause.target
                    )
                })?;
                allowed_opt = Some(match allowed_opt {
                    Some(prev) => prev.intersection(&set).copied().collect(),
                    None => set,
                });
                let mut rep_clause = clause.clone();
                rep_clause.target = target.clone();
                rep_obligations.push(rep_clause);
            }
            let allowed: Vec<u64> = allowed_opt.unwrap_or_default().into_iter().collect();

            let mut pin: Option<u64> = None;
            for clause in &data.pin_clauses {
                let ConstraintValue::Unsigned(start) = clause.value else {
                    bail!("rack start must be an integer");
                };
                ensure!(
                    pin.is_none_or(|old| old == start),
                    "conflicting placements on {target}"
                );
                pin = Some(start);
                let mut rep_clause = clause.clone();
                rep_clause.target = target.clone();
                rep_obligations.push(rep_clause);
            }

            let mut preferred = Vec::new();
            for clause in &data.pref_clauses {
                let order = (|| -> Result<Vec<u64>> {
                    ensure!(
                        clause.kind == ObjectKind::Cell,
                        "rack-unit preference requires a cell"
                    );
                    let ConstraintValue::Alternatives(order) = &clause.value else {
                        bail!("rack-unit preference requires ordered start units")
                    };
                    ensure!(!order.is_empty(), "rack-unit preference must be nonempty");
                    let order = order
                        .iter()
                        .map(|v| start_unit(v))
                        .collect::<Result<Vec<_>>>()?;
                    ensure!(
                        order.iter().collect::<BTreeSet<_>>().len() == order.len(),
                        "rack-unit preference alternatives must be distinct"
                    );
                    for start in &order {
                        ensure!(
                            allowed.contains(start),
                            "preferred rack unit {start} is outside the permitted set on {target}"
                        );
                    }
                    Ok(order)
                })()
                .with_context(|| {
                    format!(
                        "{}: {} on {}",
                        clause.source_description(),
                        clause.property.name(),
                        clause.target
                    )
                })?;
                preferred.push(order);
                let mut rep_clause = clause.clone();
                rep_clause.target = target.clone();
                rep_obligations.push(rep_clause);
            }

            let owner_term = data.owner_term.unwrap_or(root);
            let owner_count =
                structure_count_in(structure, &mut runs_cache, &mut memo, root, owner_term);
            let full_term = !data.touched_by_set
                && owner_term != root
                && weight == owner_count
                && root_chain.len() >= data.rel_chain.len();
            let term = if full_term { owner_term } else { root };
            let rel_chain = if full_term {
                data.rel_chain.clone()
            } else {
                root_chain.clone()
            };

            raw_slots.push(PlacementSlot {
                term,
                rel_chain,
                target,
                root_chain,
                root_ranges,
                full_term,
                weight,
                allowed,
                pin,
                preferred,
            });
        }
    }

    if raw_slots.is_empty() {
        return Ok(None);
    }

    raw_slots.sort_by(|a, b| a.target.cmp(&b.target));
    let mut representative = crate::verilog_constraints::uninvoked();
    representative.obligations = rep_obligations;
    Ok(Some((representative, raw_slots)))
}

fn exceeds_flat_placement_budget(slots: &[PlacementSlot]) -> bool {
    let flat_candidates = slots.iter().try_fold(1usize, |acc, s| {
        let factor = if s.allowed.is_empty() {
            1usize
        } else {
            let exp = u32::try_from(s.weight).ok()?;
            s.allowed.len().checked_pow(exp)?
        };
        acc.checked_mul(factor)
    });
    flat_candidates.is_none()
}

pub(crate) fn push_folded_rank_tiles(
    tiles: &mut Vec<(Vec<u64>, u128)>,
    ranks: &[u64],
    weight: u128,
) -> Result<()> {
    if ranks.is_empty() || weight == 0 {
        return Ok(());
    }
    let (tile, count) = if ranks.iter().all(|&r| r == ranks[0]) {
        let count = weight
            .checked_mul(ranks.len() as u128)
            .context("folded rank count overflow")?;
        (vec![ranks[0]], count)
    } else {
        (ranks.to_vec(), weight)
    };
    match tiles.last_mut() {
        Some((last_tile, last_count)) if *last_tile == tile => {
            *last_count = last_count
                .checked_add(count)
                .context("folded rank count overflow")?;
        }
        _ => tiles.push((tile, count)),
    }
    Ok(())
}

pub(crate) fn has_rack_choice_clauses(evaluated: &fabric_verilog::constraints::Evaluated) -> bool {
    evaluated.root.obligations.iter().any(|o| {
        matches!(
            o.property,
            ConstraintProperty::AllowedRackU | ConstraintProperty::PreferredRackU
        )
    }) || evaluated.scoped.iter().any(|c| {
        matches!(
            c.obligation.property,
            ConstraintProperty::AllowedRackU | ConstraintProperty::PreferredRackU
        )
    })
}

pub(crate) fn scoped_rack_search(
    cx: &crate::build::BuildCx<'_>,
    evaluated: &fabric_verilog::constraints::Evaluated,
) -> Result<Option<ScopedRackSelection>> {
    use fabric_verilog::constraints::ClauseTarget;
    if !has_rack_choice_clauses(evaluated) {
        return Ok(None);
    }
    for clause in &evaluated.scoped {
        if !rack_unit_input(clause.obligation.property) {
            continue;
        }
        if !clause.value_sets.is_empty() {
            return Ok(None);
        }
        if let ClauseTarget::Set(selector) = &clause.obligation.target {
            if selector.kind != ObjectKind::Cell || selector.scope != clause.term {
                return Ok(None);
            }
        }
    }

    let sets = cx.get::<crate::build::scoped::ScopedSets>(crate::build::constraints::Whole)?;
    let mut prepared: Vec<(
        TermKey,
        ConstraintObligation,
        Option<&crate::build::set_nodes::RelSet>,
    )> = Vec::new();
    for (ordinal, clause) in evaluated.scoped.iter().enumerate() {
        if !rack_unit_input(clause.obligation.property) {
            continue;
        }
        let (obligation, set) = match &clause.obligation.target {
            ClauseTarget::Name(_) => (clause.obligation.as_obligation()?, None),
            ClauseTarget::Set(selector) => {
                let mut named = clause.obligation.clone();
                named.target = ClauseTarget::Name(selector.marker());
                (
                    named.as_obligation()?,
                    Some(
                        sets.clauses[ordinal]
                            .target
                            .as_ref()
                            .context("missing rack choice selector set")?,
                    ),
                )
            }
        };
        prepared.push((TermKey(clause.term), obligation, set));
    }
    let scoped_clauses: Vec<(
        TermKey,
        &ConstraintObligation,
        Option<&crate::build::set_nodes::RelSet>,
    )> = prepared
        .iter()
        .map(|(term, ob, set)| (*term, ob, *set))
        .collect();

    let Some((representative, slots)) = collect_folded_slots(
        cx,
        &evaluated.root.obligations,
        &scoped_clauses,
        &sets.arena(),
        &mut |term, path| crate::build::constraints::resolve_from(cx, term, path),
    )?
    else {
        return Ok(None);
    };

    if exceeds_flat_placement_budget(&slots) {
        return Ok(Some(ScopedRackSelection::Folded {
            representative,
            slots,
        }));
    }
    Ok(scoped_choice_constraints(cx, evaluated)?.map(ScopedRackSelection::Flat))
}

pub(crate) fn select_folded(
    representative: &ConstraintSet,
    placement_slots: &[PlacementSlot],
) -> Result<Vec<FoldedPlacementPick>> {
    let parsed_slots = slots(representative)?;
    let ordinal = PLACEMENT_SEARCH
        .with(|search| search.borrow().as_ref().map(|state| state.0))
        .unwrap_or(0);
    let (mut observation, _) = candidate(&parsed_slots, representative, ordinal)?;
    let pick_by_target: BTreeMap<String, u64> = observation
        .choices
        .iter()
        .map(|c| (c.target.clone(), c.start_u))
        .collect();
    let mut tiles: Vec<(Vec<u64>, u128)> = Vec::new();
    for slot in placement_slots {
        let Some(&start_u) = pick_by_target.get(&slot.target) else {
            continue;
        };
        if slot.preferred.is_empty() {
            continue;
        }
        let mut slot_ranks = Vec::with_capacity(slot.preferred.len());
        for order in &slot.preferred {
            let rank = order
                .iter()
                .position(|&v| v == start_u)
                .unwrap_or(order.len()) as u64;
            slot_ranks.push(rank);
        }
        push_folded_rank_tiles(&mut tiles, &slot_ranks, slot.weight)?;
    }
    observation.term_ranks = Some(tiles);
    PLACEMENT_SEARCH.with(|search| {
        if let Some(state) = search.borrow_mut().as_mut() {
            state.1 = Some(observation);
        }
    });
    for slot in &parsed_slots {
        let rejection = if slot.allowed.is_empty() {
            Some(format!(
                "permitted rack units on {} have an empty intersection",
                slot.target
            ))
        } else {
            slot.pin
                .filter(|pin| !slot.allowed.contains(pin))
                .map(|pin| {
                    format!(
                        "RT_RACK_U {pin} on {} is outside its permitted rack units",
                        slot.target
                    )
                })
        };
        if let Some(message) = rejection {
            return Err(ConstraintRejection::new(message)
                .with_obligations(slot.clauses.iter().copied(), representative)
                .into());
        }
    }
    Ok(placement_slots
        .iter()
        .map(|slot| FoldedPlacementPick {
            term: slot.term,
            rel_chain: slot.rel_chain.clone(),
            start_u: pick_by_target[&slot.target],
            pinned: slot.pin.is_some(),
            full_term: slot.full_term,
            root_chain: slot.root_chain.clone(),
            root_ranges: slot.root_ranges.clone(),
        })
        .collect())
}

pub(crate) fn saved_rack_search(
    capture: &crate::build::scoped::evaluation_capture::Capture,
    model: &fabric_model::normalized::Model,
) -> Result<SavedRackConstraints> {
    use crate::build::{set_nodes, wiring::Structure as _, LocalCell};
    use fabric_verilog::constraints::ClauseTarget;
    use std::sync::Arc;

    let (root, blocks) = capture
        .choice_blocks(model, rack_unit_input, "rack-unit")?
        .context("missing captured rack-unit declarations")?;
    let (inventory, inv_slots) = set_nodes::saved_cell_inventory(model)?;
    let mut arena = set_nodes::SetArena::default();
    let mut prepared: Vec<(TermKey, ConstraintObligation, Option<set_nodes::RelSet>)> =
        Vec::with_capacity(blocks.len());
    for (term, clause) in &blocks {
        let (obligation, set) = match &clause.target {
            ClauseTarget::Name(_) => (clause.as_obligation()?, None),
            ClauseTarget::Set(selector) => {
                let author = model.terms[term].variant_of.unwrap_or(*term);
                ensure!(
                    selector.kind == ObjectKind::Cell
                        && (selector.scope == term.0 || selector.scope == author.0),
                    "saved rack-unit selector names a different declaring scope or object"
                );
                let mut orig_selector = selector.clone();
                orig_selector.scope = author.0;
                let mut named = clause.clone();
                named.target = ClauseTarget::Name(selector.marker());
                (
                    named.as_obligation()?,
                    Some(
                        arena
                            .add_ref(&inventory, &orig_selector, u64::MAX, &inv_slots)?
                            .context("empty saved rack-unit selector")?,
                    ),
                )
            }
        };
        prepared.push((*term, obligation, set));
    }
    let scoped_refs: Vec<(TermKey, &ConstraintObligation, Option<&set_nodes::RelSet>)> = prepared
        .iter()
        .map(|(t, ob, set)| (*t, ob, set.as_ref()))
        .collect();

    let mut index_cache: std::collections::HashMap<
        TermKey,
        Arc<std::collections::HashMap<String, LocalCell>>,
    > = std::collections::HashMap::new();
    let mut resolve_fn = |start: TermKey, target: &str| {
        crate::build::constraints::resolve_through(model, start, target, &mut |term| {
            if let Some(cached) = index_cache.get(&term) {
                return Ok(Arc::clone(cached));
            }
            let mut map = std::collections::HashMap::new();
            for i in 0..model.cell_count(term) {
                let cell = LocalCell(i as u32);
                map.insert(model.render_cell(term, cell), cell);
            }
            let arc = Arc::new(map);
            index_cache.insert(term, Arc::clone(&arc));
            Ok(arc)
        })
    };

    let (representative, folded_slots) = collect_folded_slots(
        model,
        &root.obligations,
        &scoped_refs,
        &arena,
        &mut resolve_fn,
    )?
    .context("saved rack-unit declarations contain no permitted rack slots")?;

    if exceeds_flat_placement_budget(&folded_slots) {
        let weights: BTreeMap<String, u128> = folded_slots
            .into_iter()
            .map(|slot| (slot.target, slot.weight))
            .collect();
        return Ok(SavedRackConstraints::Folded {
            constraints: representative,
            weights,
        });
    }

    if blocks
        .iter()
        .any(|(_, c)| matches!(c.target, ClauseTarget::Set(_)))
    {
        return Ok(SavedRackConstraints::Flat(saved_selector_constraints(
            capture, model,
        )?));
    }

    // Flat non-selector capture: expand from captured blocks & root.
    let mut placed = Vec::new();
    for (term, clause) in blocks {
        for n in 0..model.placement_counts[&term] {
            let owner = if model.terms[&term].variant_of.is_some() {
                model.variant_path_at(term, n)?
            } else {
                model.nth_free_path(term, n)?
            }
            .context("missing placement for saved rack-unit choice")?;
            placed.push(crate::constraint_blocks::placed_obligation(
                &clause, &owner,
            )?);
        }
    }
    Ok(SavedRackConstraints::Flat(rack_selection(root, placed)?))
}

pub(crate) fn folded_fixed_rack_clauses(
    capture: &crate::build::scoped::evaluation_capture::Capture,
    model: &fabric_model::normalized::Model,
    representative: &ConstraintSet,
) -> Result<Vec<ConstraintObligation>> {
    use crate::build::{set_nodes, wiring::Structure as _, LocalCell};
    use fabric_verilog::constraints::ClauseTarget;
    use std::sync::Arc;

    let rep_targets: BTreeSet<&str> = representative
        .obligations
        .iter()
        .map(|clause| clause.target.as_str())
        .collect();
    let mut index_cache: std::collections::HashMap<
        TermKey,
        Arc<std::collections::HashMap<String, LocalCell>>,
    > = std::collections::HashMap::new();
    let mut resolve_fn = |start: TermKey, target: &str| {
        crate::build::constraints::resolve_through(model, start, target, &mut |term| {
            if let Some(cached) = index_cache.get(&term) {
                return Ok(Arc::clone(cached));
            }
            let mut map = std::collections::HashMap::new();
            for i in 0..model.cell_count(term) {
                let cell = LocalCell(i as u32);
                map.insert(model.render_cell(term, cell), cell);
            }
            let arc = Arc::new(map);
            index_cache.insert(term, Arc::clone(&arc));
            Ok(arc)
        })
    };

    let mut visited_owners = BTreeSet::<(TermKey, String)>::new();
    let mut rep_prefixes = BTreeSet::<String>::new();
    let mut clauses = Vec::new();
    for target in &rep_targets {
        let Some(resolved) = resolve_fn(model.root, target)? else {
            continue;
        };
        let mut prefix = String::new();
        for &(parent, cell) in &resolved.chain {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(&model.render_cell(parent, cell));
            let child = model.child(parent, cell);
            visited_owners.insert((child, prefix.clone()));
            rep_prefixes.insert(prefix.clone());
        }
    }

    for clause in &capture.root_constraints().obligations {
        if clause.property == ConstraintProperty::RackU
            && !rep_targets.contains(clause.target.as_str())
        {
            clauses.push(clause.clone());
        }
    }

    let mut arena = set_nodes::SetArena::default();
    let mut inv_cache = None;

    for clause in capture.block_rack_clauses(model.root, model.root) {
        if let ClauseTarget::Set(selector) = &clause.target {
            if selector.kind != ObjectKind::Cell || selector.scope != model.root.0 {
                continue;
            }
            if inv_cache.is_none() {
                inv_cache = Some(set_nodes::saved_cell_inventory(model)?);
            }
            let (inventory, inv_slots) = inv_cache.as_ref().unwrap();
            let Some(set) = arena.add_ref(inventory, selector, u64::MAX, inv_slots)? else {
                continue;
            };
            let mut named = clause.clone();
            for name in rack_member_names(model, &arena, &set)? {
                if !rep_targets.contains(name.as_str())
                    && name
                        .rsplit_once('/')
                        .is_some_and(|(parent, _)| rep_prefixes.contains(parent))
                {
                    named.target = ClauseTarget::Name(name);
                    clauses.push(named.as_obligation()?);
                }
            }
        }
    }

    for (owner_term, owner_path) in visited_owners {
        let author = model.terms[&owner_term].variant_of.unwrap_or(owner_term);
        for clause in capture.block_rack_clauses(owner_term, author) {
            match &clause.target {
                ClauseTarget::Name(_) => {
                    let placed = crate::constraint_blocks::placed_obligation(&clause, &owner_path)?;
                    if !rep_targets.contains(placed.target.as_str()) {
                        clauses.push(placed);
                    }
                }
                ClauseTarget::Set(selector) => {
                    if selector.kind != ObjectKind::Cell
                        || (selector.scope != owner_term.0 && selector.scope != author.0)
                    {
                        continue;
                    }
                    if inv_cache.is_none() {
                        inv_cache = Some(set_nodes::saved_cell_inventory(model)?);
                    }
                    let (inventory, inv_slots) = inv_cache.as_ref().unwrap();
                    let mut orig_selector = selector.clone();
                    orig_selector.scope = author.0;
                    let Some(set) =
                        arena.add_ref(inventory, &orig_selector, u64::MAX, inv_slots)?
                    else {
                        continue;
                    };
                    let mut named = clause.clone();
                    for name in rack_member_names(model, &arena, &set)? {
                        named.target = ClauseTarget::Name(name);
                        let placed =
                            crate::constraint_blocks::placed_obligation(&named, &owner_path)?;
                        if !rep_targets.contains(placed.target.as_str()) {
                            clauses.push(placed);
                        }
                    }
                }
            }
        }
    }

    Ok(clauses)
}

pub(crate) fn rack_ranks_of(
    assessments: &[PlacementPreferenceAssessment],
    weights: Option<&BTreeMap<String, u128>>,
) -> Result<Vec<(Vec<u64>, u128)>> {
    let Some(weights) = weights else {
        let flat: Vec<u64> = assessments.iter().map(|a| a.rank).collect();
        return Ok(if flat.is_empty() {
            Vec::new()
        } else {
            vec![(flat, 1)]
        });
    };
    let mut tiles: Vec<(Vec<u64>, u128)> = Vec::new();
    let mut idx = 0;
    while idx < assessments.len() {
        let target = &assessments[idx].target;
        let end = assessments[idx..]
            .iter()
            .position(|a| &a.target != target)
            .map_or(assessments.len(), |offset| idx + offset);
        let weight = *weights
            .get(target)
            .with_context(|| format!("missing folded rack weight for {target}"))?;
        let slice: Vec<u64> = assessments[idx..end].iter().map(|a| a.rank).collect();
        push_folded_rank_tiles(&mut tiles, &slice, weight)?;
        idx = end;
    }
    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::LocalCell;
    use crate::verilog_route_choice::tile_rle_cmp;
    use std::cmp::Ordering;
    use std::time::Instant;

    fn make_slot(
        target: &str,
        allowed: Vec<u64>,
        pin: Option<u64>,
        preferred: Vec<Vec<u64>>,
        weight: u128,
    ) -> PlacementSlot {
        PlacementSlot {
            term: TermKey(0),
            rel_chain: vec![(TermKey(0), LocalCell(0))],
            target: target.to_owned(),
            root_chain: vec![(TermKey(0), LocalCell(0))],
            root_ranges: vec![Some((0, weight as u32))],
            full_term: false,
            weight,
            allowed,
            pin,
            preferred,
        }
    }

    fn obligation(
        target: &str,
        property: ConstraintProperty,
        value: ConstraintValue,
    ) -> ConstraintObligation {
        ConstraintObligation {
            target: target.to_owned(),
            kind: ObjectKind::Cell,
            property,
            value,
            origins: Vec::new(),
            is_default: false,
            scope: None,
        }
    }

    #[test]
    fn exceeds_flat_placement_budget_uses_exact_cartesian_overflow_without_count_cap() {
        let fixed_many = [make_slot("r/a", vec![1], None, Vec::new(), 1000)];
        assert!(!exceeds_flat_placement_budget(&fixed_many));

        let bits = usize::BITS as u128;
        let fits = [make_slot("r/a", vec![1, 2], None, Vec::new(), bits - 1)];
        assert!(!exceeds_flat_placement_budget(&fits));

        let overflows = [make_slot("r/a", vec![1, 2], None, Vec::new(), bits)];
        assert!(exceeds_flat_placement_budget(&overflows));

        let split_overflows = [
            make_slot("r/a", vec![1, 2], None, Vec::new(), bits / 2),
            make_slot("r/b", vec![1, 2], None, Vec::new(), bits / 2),
        ];
        assert!(exceeds_flat_placement_budget(&split_overflows));
    }

    #[test]
    fn select_folded_million_weight_multi_preference_is_o_clauses_and_matches_oracle() {
        let mut rep = crate::verilog_constraints::uninvoked();
        rep.obligations = vec![
            obligation(
                "r[0]/a",
                ConstraintProperty::AllowedRackU,
                ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
            ),
            obligation(
                "r[0]/a",
                ConstraintProperty::PreferredRackU,
                ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
            ),
            obligation(
                "r[0]/a",
                ConstraintProperty::PreferredRackU,
                ConstraintValue::Alternatives(vec!["2".into(), "1".into()]),
            ),
            obligation(
                "r[0]/b",
                ConstraintProperty::AllowedRackU,
                ConstraintValue::Alternatives(vec!["3".into(), "4".into()]),
            ),
            obligation(
                "r[0]/b",
                ConstraintProperty::PreferredRackU,
                ConstraintValue::Alternatives(vec!["4".into(), "3".into()]),
            ),
            obligation(
                "r[0]/b",
                ConstraintProperty::PreferredRackU,
                ConstraintValue::Alternatives(vec!["4".into(), "3".into()]),
            ),
        ];
        let slots = vec![
            make_slot(
                "r[0]/a",
                vec![1, 2],
                None,
                vec![vec![1, 2], vec![2, 1]],
                1_000_000,
            ),
            make_slot(
                "r[0]/b",
                vec![3, 4],
                None,
                vec![vec![4, 3], vec![4, 3]],
                2_000_000,
            ),
        ];
        let weights = BTreeMap::from([
            ("r[0]/a".to_owned(), 1_000_000u128),
            ("r[0]/b".to_owned(), 2_000_000u128),
        ]);

        let start = Instant::now();
        let (picks, obs) = with_placement_candidate(0, || select_folded(&rep, &slots));
        let elapsed = start.elapsed();
        let picks = picks.unwrap();
        let obs = obs.unwrap();
        assert!(
            elapsed.as_millis() < 50,
            "select_folded took too long: {elapsed:?}"
        );
        assert_eq!(picks.len(), 2);
        let expected_tiles = vec![(vec![0, 1], 1_000_000u128), (vec![1], 4_000_000u128)];
        assert_eq!(obs.term_ranks.as_ref(), Some(&expected_tiles));
        assert_eq!(
            rack_ranks_of(&obs.assessments, Some(&weights)).unwrap(),
            expected_tiles
        );

        let cmp_start = Instant::now();
        assert_eq!(
            tile_rle_cmp(&[(vec![0, 1], 1_000_000)], &[(vec![1, 0], 1_000_000)]),
            Ordering::Less
        );
        assert_eq!(
            tile_rle_cmp(&[(vec![0, 1], 1_000_000)], &[(vec![0, 1, 0, 1], 500_000)]),
            Ordering::Equal
        );
        assert_eq!(
            tile_rle_cmp(
                &[(vec![0, 1], 1_000_000_000_000_000_000)],
                &[(vec![0, 1], 999_999_999_999_999_999), (vec![0, 2], 1),],
            ),
            Ordering::Less
        );
        assert!(cmp_start.elapsed().as_millis() < 10);
    }
}
