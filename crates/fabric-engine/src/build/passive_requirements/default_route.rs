//! Default choices for a completely covered complement of ranked paths.
use super::{
    cable_domain, mated_end, Mates, ModeFailureSite, ModeSource, NamedModes, NetCables, RouteSet,
    TemplateModes,
};
use crate::build::{
    least::join,
    wiring::{self, LanePath, Pinned, Step, WireSource},
    LocalCell,
};
use crate::verilog_constraints::ConfiguredCable;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::constraints::ConstraintSet;
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

mod grouped;
pub(super) mod grouped_lanes;
pub(super) mod owned_routes;

pub(super) enum Defaults {
    Single(LanePath),
    Composed {
        terms: BTreeMap<TermKey, super::CableModes>,
        local: LocalDefaults,
    },
    Rejected(String, anyhow::Error),
}

#[derive(Default)]
pub(super) struct LocalDefaults {
    pub(super) paths: Vec<LanePath>,
    pub(super) closed_cables: Vec<(Vec<LocalCell>, ConfiguredCable)>,
    pub(super) incompatible: Vec<Vec<LocalCell>>,
}

impl LocalDefaults {
    fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.closed_cables.is_empty() && self.incompatible.is_empty()
    }
}

/// Count physical cables below each definition. The same count applies to
/// every placement and is never expanded into a list of cables.
pub(super) fn cable_count(
    source: &impl WireSource,
    term: TermKey,
    counts: &mut BTreeMap<TermKey, u128>,
) -> Result<u128> {
    if let Some(&count) = counts.get(&term) {
        return Ok(count);
    }
    let count = if source.kind(term)? == Some(ComponentKind::Cable) {
        1
    } else {
        (0..source.cell_count(term)).try_fold(0u128, |count, index| {
            let child = source.child(term, LocalCell(index as u32));
            count
                .checked_add(cable_count(source, child, counts)?)
                .context("passive cable count overflow")
        })?
    };
    counts.insert(term, count);
    Ok(count)
}

pub(super) fn of(
    source: &impl WireSource,
    scope: TermKey,
    prefix: &str,
    named: &RouteSet,
    constraints: &ConstraintSet,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    bundled_contacts: bool,
) -> Result<Option<Defaults>> {
    let selected: BTreeSet<&[LocalCell]> = named.values().flatten().map(Vec::as_slice).collect();
    let mut counts = BTreeMap::new();
    let total = cable_count(source, scope, &mut counts)?;
    let remaining = total
        .checked_sub(selected.len() as u128)
        .context("named passive routes exceed the physical cable inventory")?;
    if remaining < 2 {
        return Ok(None);
    }
    let covered = covered_prefixes(selected.iter().copied());

    let seed = first_seed(source, scope, &counts, &covered)?;
    if let Some((path, needs_mode)) =
        complete_path(source, scope, prefix, &seed, remaining, &selected, bound_of)?
    {
        // Fixed paths already publish their complete modes via the ordinary fold.
        return Ok(needs_mode.then_some(Defaults::Single(path)));
    }
    grouped::prove(
        source,
        scope,
        &counts,
        &selected,
        constraints,
        bound_of,
        false,
        bundled_contacts,
        None,
    )
}

/// Establish the complete complement of named, locally closed direct cables.
pub(super) fn of_closed_cables(
    source: &impl WireSource,
    scope: TermKey,
    selected: &BTreeSet<&[LocalCell]>,
    constraints: &ConstraintSet,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<Defaults>> {
    let mut counts = BTreeMap::new();
    let total = cable_count(source, scope, &mut counts)?;
    if selected.len() as u128 == total {
        return Ok(Some(Defaults::Composed {
            terms: BTreeMap::new(),
            local: LocalDefaults::default(),
        }));
    }
    grouped::prove(
        source,
        scope,
        &counts,
        selected,
        constraints,
        bound_of,
        true,
        false,
        None,
    )
}

pub(super) enum RankedGroups {
    Selected(NamedModes, TemplateModes),
    Rejected(ModeFailureSite, anyhow::Error),
}

/// Least natural placement of a type inside this declaring scope, visiting
/// each definition once. Only rejection witnesses need this lookup.
fn first_below(
    source: &impl WireSource,
    scope: TermKey,
    target: TermKey,
    memo: &mut BTreeMap<TermKey, Option<String>>,
) -> Option<String> {
    if scope == target {
        return Some(String::new());
    }
    if let Some(known) = memo.get(&scope) {
        return known.clone();
    }
    let first = (0..source.cell_count(scope))
        .filter_map(|index| {
            let cell = LocalCell(index as u32);
            let rest = first_below(source, source.child(scope, cell), target, memo)?;
            Some(join(&source.render_cell(scope, cell), &rest))
        })
        .min_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    memo.insert(scope, first.clone());
    first
}

/// Close each addressed component once, then solve the counted complement
/// using the ordinary defaults.
pub(super) fn ranked_groups(
    source: &impl ModeSource,
    (root, prefix): (TermKey, &str),
    routes: &RouteSet,
    direct_cables: &BTreeMap<String, Vec<LocalCell>>,
    constraints: &ConstraintSet,
    net_cables: &NetCables,
    objectives: &[String],
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<RankedGroups>> {
    if routes.is_empty()
        || (prefix.is_empty() && source.first_placement(root).as_deref() != Some(""))
    {
        return Ok(None);
    }
    let mut has_grouped_cable = false;
    for chain in routes.values().flatten() {
        let term = *wiring::terms_along(source, root, chain)
            .last()
            .expect("a named cable");
        if bound_of(term)?.is_some_and(|bound| {
            bound.specification.terminals.len() > 2 && !crate::verilog_harness::is_harness(&bound)
        }) {
            has_grouped_cable = true;
            break;
        }
    }
    if !has_grouped_cable {
        return Ok(None);
    }
    let first_placement = |term| {
        if prefix.is_empty() {
            source.first_placement(term)
        } else {
            first_below(source, root, term, &mut BTreeMap::new()).map(|rest| join(prefix, &rest))
        }
    };
    let mut failures = grouped_lanes::Failures {
        first_placement: &first_placement,
        first: None,
        cable: None,
    };
    let index = crate::verilog_constraints::PassivePathIndex::new(constraints, net_cables);
    let preferences = grouped_lanes::Preferences {
        prefix,
        constraints,
        net_cables,
        objectives,
        index: &index,
        check_hard: constraints
            .obligations
            .iter()
            .any(|clause| super::hard_requirement(clause.property)),
    };
    let mut covered = grouped::Covered::default();
    let mut cables = BTreeSet::new();
    let mut chosen = NamedModes::new();
    // The independent cable phase considers one cable with all its mated
    // net clauses. It includes direct cables whose routes need no path vote.
    for (name, chain) in direct_cables {
        let Some(domain) = cable_domain(
            source,
            root,
            chain,
            name,
            Mates::ClosedDeviceMates,
            bound_of,
        )?
        else {
            return Ok(None);
        };
        let Some(selection) = preferences.select_cable(name, &domain.bound, &domain.candidates)?
        else {
            return Ok(None);
        };
        match selection {
            Ok(mode) => {
                chosen.insert(name.clone(), (chain.clone(), mode));
            }
            Err(error) => failures.record_cable(name, error),
        }
        covered.add(chain);
        cables.insert(chain.clone());
    }
    for route in routes.values() {
        if route.iter().all(|chain| covered.contains(chain)) {
            continue;
        }
        let seed = route.first().expect("a named passive route has cables");
        let Some(group) = grouped_lanes::prove(
            source,
            root,
            seed,
            &covered,
            bound_of,
            &mut failures,
            Some(&preferences),
        )?
        else {
            return Ok(None);
        };
        if route.iter().any(|chain| !group.cables.contains(chain)) {
            return Ok(None);
        }
        for chain in group.cables {
            covered.add(&chain);
            cables.insert(chain);
        }
        for (chain, mode) in group.modes {
            let name = join(prefix, &wiring::render_chain(source, root, &chain));
            if chosen.insert(name, (chain, mode)).is_some() {
                return Ok(None);
            }
        }
    }
    let failed_names = (failures.first.is_some() || failures.cable.is_some()).then(|| {
        cables
            .iter()
            .map(|chain| join(prefix, &wiring::render_chain(source, root, chain)))
            .collect::<BTreeSet<_>>()
    });
    if net_cables.values().any(|cables| {
        cables.is_empty()
            || cables.iter().any(|name| {
                !failed_names
                    .as_ref()
                    .map_or_else(|| chosen.contains_key(name), |paths| paths.contains(name))
            })
    }) {
        return Ok(None);
    }
    let mut counts = BTreeMap::new();
    let count = cable_count(source, root, &mut counts)?;
    let defaults = if count == cables.len() as u128 {
        Defaults::Composed {
            terms: BTreeMap::new(),
            local: LocalDefaults::default(),
        }
    } else {
        let selected = cables.iter().map(Vec::as_slice).collect();
        let Some(defaults) = grouped::prove(
            source,
            root,
            &counts,
            &selected,
            constraints,
            bound_of,
            false,
            false,
            Some(&first_placement),
        )?
        else {
            return Ok(None);
        };
        defaults
    };
    if let Some((name, error)) = failures.cable {
        return Ok(Some(RankedGroups::Rejected(
            ModeFailureSite::Cable(name),
            error,
        )));
    }
    match defaults {
        Defaults::Rejected(first, error) => {
            let (first, error) = failures
                .first
                .filter(|(selected, _)| {
                    fabric_model::path_order::compare_paths(selected, &first).is_lt()
                })
                .unwrap_or((first, error));
            Ok(Some(RankedGroups::Rejected(
                ModeFailureSite::PassivePath(first),
                error,
            )))
        }
        Defaults::Composed { terms, local }
            if local.paths.is_empty() && local.incompatible.is_empty() =>
        {
            if let Some((first, error)) = failures.first {
                return Ok(Some(RankedGroups::Rejected(
                    ModeFailureSite::PassivePath(first),
                    error,
                )));
            }
            for (chain, mode) in local.closed_cables {
                let name = join(prefix, &wiring::render_chain(source, root, &chain));
                if chosen.insert(name, (chain, mode)).is_some() {
                    return Ok(None);
                }
            }
            Ok(Some(RankedGroups::Selected(chosen, terms)))
        }
        _ => Ok(None),
    }
}

pub(super) fn unranked(
    source: &impl WireSource,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    first_placement: &dyn Fn(TermKey) -> Option<String>,
) -> Result<Option<Result<BTreeMap<TermKey, super::CableModes>>>> {
    let scope = source.root();
    let mut counts = BTreeMap::new();
    cable_count(source, scope, &mut counts)?;
    match grouped::prove(
        source,
        scope,
        &counts,
        &BTreeSet::new(),
        &crate::verilog_constraints::uninvoked(),
        bound_of,
        false,
        false,
        Some(first_placement),
    )? {
        Some(Defaults::Composed { terms, local }) if local.is_empty() => Ok(Some(Ok(terms))),
        Some(Defaults::Rejected(_, error)) => Ok(Some(Err(error))),
        None => Ok(None),
        _ => anyhow::bail!("unranked passive choices must have term owners"),
    }
}

pub(super) fn covered_prefixes<'a>(
    selected: impl Iterator<Item = &'a [LocalCell]>,
) -> BTreeMap<&'a [LocalCell], u128> {
    let mut covered = BTreeMap::<&[LocalCell], u128>::new();
    for chain in selected {
        for depth in 1..=chain.len() {
            *covered.entry(&chain[..depth]).or_default() += 1;
        }
    }
    covered
}

/// Descend only one branch, reading the cable populations of its local types.
pub(super) fn first_seed(
    source: &impl WireSource,
    scope: TermKey,
    counts: &BTreeMap<TermKey, u128>,
    covered: &BTreeMap<&[LocalCell], u128>,
) -> Result<Vec<LocalCell>> {
    let mut seed = Vec::new();
    let mut term = scope;
    while source.kind(term)? != Some(ComponentKind::Cable) {
        let mut next = None;
        for cell in (0..source.cell_count(term)).map(|i| LocalCell(i as u32)) {
            let child = source.child(term, cell);
            seed.push(cell);
            if counts[&child] > covered.get(seed.as_slice()).copied().unwrap_or(0) {
                next = Some(child);
                break;
            }
            seed.pop();
        }
        term = next.context("the unselected cable has no physical placement")?;
    }
    ensure!(!seed.is_empty(), "a passive cable has no placing cell");
    Ok(seed)
}

fn complete_path(
    source: &impl WireSource,
    scope: TermKey,
    prefix: &str,
    seed: &[LocalCell],
    remaining: u128,
    selected: &BTreeSet<&[LocalCell]>,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<(LanePath, bool)>> {
    verified_path(
        source,
        scope,
        prefix,
        seed,
        |cables| cables.len() as u128 == remaining && cables.is_disjoint(selected),
        bound_of,
    )
}

fn verified_path(
    source: &impl WireSource,
    scope: TermKey,
    prefix: &str,
    seed: &[LocalCell],
    covers: impl Fn(&BTreeSet<&[LocalCell]>) -> bool,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<(LanePath, bool)>> {
    let Some(path) = trace_seed(source, scope, seed).ok().flatten() else {
        // Other shapes are still judged by their ordinary path/optical checks.
        return Ok(None);
    };
    for end in [&path.start, &path.end] {
        let ty = *wiring::terms_along(source, scope, &end.chain)
            .last()
            .expect("an end");
        if !source.kind(ty)?.is_some_and(ComponentKind::is_device) {
            return Ok(None);
        }
    }
    let mut actual = BTreeSet::new();
    for chain in path.cables() {
        if !actual.insert(chain.as_slice()) {
            return Ok(None);
        }
    }
    if !actual.contains(seed) || !covers(&actual) {
        return Ok(None);
    }

    let mut needs_mode = false;
    for chain in actual {
        let name = join(prefix, &wiring::render_chain(source, scope, chain));
        let Some(domain) =
            cable_domain(source, scope, chain, &name, Mates::PassiveRoute, bound_of)?
        else {
            return Ok(None);
        };
        needs_mode |= domain.bound.modes.len() > 1;
    }
    Ok(Some((path, needs_mode)))
}

/// One mate leads through the seed to a device. Walk back from that device
/// to get the whole route, even when the seed is an interior segment.
pub(super) fn trace_seed(
    source: &impl WireSource,
    scope: TermKey,
    seed: &[LocalCell],
) -> Result<Option<LanePath>> {
    trace_seed_pin(
        source,
        scope,
        &Pinned {
            chain: seed.to_vec(),
            pin: super::LocalPin(0),
        },
    )
}

fn trace_seed_pin(
    source: &impl WireSource,
    scope: TermKey,
    pin: &Pinned,
) -> Result<Option<LanePath>> {
    let Some(ends) = wiring::net_ends(source, scope, pin)? else {
        return Ok(None);
    };
    let Some(mate) = mated_end(&ends).and_then(|end| end.outer.as_ref()) else {
        return Ok(None);
    };
    let Some(forward) = wiring::lane_path_from(source, scope, mate)? else {
        return Ok(None);
    };
    let Some(path) = wiring::lane_path_from(source, scope, &forward.end)? else {
        return Ok(None);
    };
    let Some(reverse) = wiring::lane_path_from(source, scope, &path.end)? else {
        return Ok(None);
    };
    let reciprocal = path.start == reverse.end
        && path.steps.len() == reverse.steps.len()
        && path
            .steps
            .iter()
            .zip(reverse.steps.iter().rev())
            .all(|(a, b)| match (a, b) {
                (
                    Step::Segment { cable, from, to },
                    Step::Segment {
                        cable: back,
                        from: end,
                        to: start,
                    },
                ) => cable == back && from == start && to == end,
                (
                    Step::Crossing { panel, from, to },
                    Step::Crossing {
                        panel: back,
                        from: end,
                        to: start,
                    },
                ) => panel == back && from == start && to == end,
                _ => false,
            });
    Ok(reciprocal.then_some(path))
}
