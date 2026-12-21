//! A passive cable has one operating mode even when its lanes close on different paths.
use super::{grouped::Covered, trace_seed_pin};
use crate::build::{
    internal::LocalPin,
    least::join,
    passive_requirements::{cable_domain_for_mates, insert_route, CableDomain, Mates, RouteSet},
    wiring::{self, LanePath, Pinned, Step, WireSource},
    LocalCell,
};
use crate::verilog_constraints::{
    passive_path_choices, uninvoked, ConfiguredCable, ConstraintRejection, PassivePathIndex,
};
use anyhow::{Context, Result};
use fabric_model::{normalized::TermKey, path_order::compare_paths};
use fabric_verilog::{
    constraints::ConstraintSet,
    specification::{BoundSpecification, ComponentKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(super) struct Failures<'a> {
    pub(super) first_placement: &'a dyn Fn(TermKey) -> Option<String>,
    pub(super) first: Option<(String, anyhow::Error)>,
    pub(super) cable: Option<(String, anyhow::Error)>,
}

impl Failures<'_> {
    pub(super) fn record_cable(&mut self, name: &str, error: anyhow::Error) {
        if self
            .cable
            .as_ref()
            .is_none_or(|(old, _)| name < old.as_str())
        {
            self.cable = Some((name.to_owned(), error));
        }
    }
}

type Chain = Vec<LocalCell>;

pub(super) struct Component {
    pub(super) cables: BTreeSet<Chain>,
    pub(super) modes: Vec<(Chain, ConfiguredCable)>,
}

pub(super) struct Preferences<'a> {
    pub(super) prefix: &'a str,
    pub(super) constraints: &'a ConstraintSet,
    pub(super) net_cables: &'a super::super::NetCables,
    pub(super) objectives: &'a [String],
    pub(super) index: &'a PassivePathIndex<'a>,
    pub(super) check_hard: bool,
}

impl Preferences<'_> {
    pub(super) fn select_cable(
        &self,
        name: &str,
        bound: &BoundSpecification,
        modes: &[ConfiguredCable],
    ) -> Result<Option<Result<ConfiguredCable>>> {
        let Some(selection) = self
            .index
            .cable_selection(self.constraints, self.objectives, name)
        else {
            return Ok(None);
        };
        let (_, unknown) = crate::verilog_cable_rows::cable_length(name, bound)?;
        Ok(Some(selection.select_with(
            name,
            modes,
            self.net_cables,
            unknown.as_deref(),
        )))
    }
}

/// Prove the whole local cable component reached by a lane. Every terminal
/// of every cable contributes its real path, but placed copies of the owner
/// share the result. Each path checks a common tuple in visit order.
/// A shared cable keeps the last configuration selected for it.
pub(super) fn prove(
    source: &impl WireSource,
    owner: TermKey,
    seed: &[LocalCell],
    covered: &Covered,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    failures: &mut Failures<'_>,
    preferences: Option<&Preferences<'_>>,
) -> Result<Option<Component>> {
    let mut domains = BTreeMap::new();
    let Some(whole) = component_paths(
        source,
        owner,
        seed,
        |cable| covered.contains(cable),
        |_, cable| {
            let name = join(
                preferences.map_or("", |p| p.prefix),
                &wiring::render_chain(source, owner, cable),
            );
            let Some(domain) = cable_domain_for_mates(
                source,
                owner,
                cable,
                &name,
                Mates::GroupedPassiveRoute,
                bound_of,
            )?
            else {
                return Ok(None);
            };
            if domain.candidates.is_empty() {
                return Ok(None);
            }
            let pins = domain.bound.specification.terminals.len();
            domains.insert(cable.to_vec(), domain);
            Ok(Some(pins))
        },
    )?
    else {
        return Ok(None);
    };
    // Addressed scalar paths use the same closure when they share a
    // search with a grouped component. Ordinary scalar defaults have
    // already been handled by the caller's scalar proof.
    if !whole.grouped && preferences.is_none() {
        return Ok(None);
    }
    let mut routes = RouteSet::new();
    for path in whole.paths {
        insert_route(source, owner, &mut routes, path)?;
    }
    choose(source, owner, domains, routes, failures, preferences)
}

pub(in crate::build::passive_requirements) struct PhysicalComponent {
    pub(in crate::build::passive_requirements) paths: Vec<LanePath>,
    pub(in crate::build::passive_requirements) cables: BTreeSet<Chain>,
    pub(in crate::build::passive_requirements) grouped: bool,
}

/// Follow each terminal of every cable in the component. Both mode ranking
/// and stock selection need the same reciprocal paths, including the lanes
/// adjacent to the initially addressed scalar segment.
pub(in crate::build::passive_requirements) fn component_paths(
    source: &impl WireSource,
    owner: TermKey,
    seed: &[LocalCell],
    covered: impl Fn(&[LocalCell]) -> bool,
    mut terminals_of: impl FnMut(TermKey, &[LocalCell]) -> Result<Option<usize>>,
) -> Result<Option<PhysicalComponent>> {
    let mut cables = BTreeSet::new();
    let mut used = BTreeSet::new();
    let mut paths = Vec::new();
    let mut pending = vec![Pinned {
        chain: seed.to_vec(),
        pin: LocalPin(0),
    }];
    let mut grouped = false;
    let mut expected_pins = 0usize;
    while let Some(pin) = pending.pop() {
        if used.contains(&pin) {
            continue;
        }
        let Some(path) = trace_seed_pin(source, owner, &pin).ok().flatten() else {
            return Ok(None);
        };
        if path.cables().count() < 2 {
            return Ok(None);
        }
        for end in [&path.start, &path.end] {
            let term = *wiring::terms_along(source, owner, &end.chain)
                .last()
                .expect("a path end");
            if !source.kind(term)?.is_some_and(ComponentKind::is_device) {
                return Ok(None);
            }
        }
        let mut found_seed = false;
        for step in &path.steps {
            let Step::Segment { cable, from, to } = step else {
                continue;
            };
            if covered(cable) {
                return Ok(None);
            }
            for terminal in [from, to] {
                let visit = Pinned {
                    chain: cable.clone(),
                    pin: *terminal,
                };
                found_seed |= visit == pin;
                if !used.insert(visit) {
                    return Ok(None);
                }
            }
            if cables.insert(cable.clone()) {
                let term = *wiring::terms_along(source, owner, cable)
                    .last()
                    .expect("a cable term");
                let Some(pins) = terminals_of(term, cable)? else {
                    return Ok(None);
                };
                grouped |= pins > 2;
                expected_pins = expected_pins
                    .checked_add(pins)
                    .context("physical cable terminals overflow")?;
                for terminal in (0..pins).map(|index| LocalPin(index as u32)) {
                    if !wiring::terminal_net_closes_in(source, owner, cable, terminal)? {
                        return Ok(None);
                    }
                    pending.push(Pinned {
                        chain: cable.clone(),
                        pin: terminal,
                    });
                }
            }
        }
        if !found_seed {
            return Ok(None);
        }
        paths.push(path);
    }
    Ok((expected_pins == used.len()).then_some(PhysicalComponent {
        paths,
        cables,
        grouped,
    }))
}

fn choose(
    source: &impl WireSource,
    owner: TermKey,
    domains: BTreeMap<Chain, CableDomain>,
    routes: RouteSet,
    failures: &mut Failures<'_>,
    preferences: Option<&Preferences<'_>>,
) -> Result<Option<Component>> {
    let mut names = BTreeMap::new();
    let mut components = BTreeMap::new();
    let mut candidates = BTreeMap::new();
    let mut cables = BTreeSet::new();
    for (chain, domain) in domains {
        let name = join(
            preferences.map_or("", |p| p.prefix),
            &wiring::render_chain(source, owner, &chain),
        );
        names.insert(chain.clone(), name.clone());
        components.insert(name.clone(), domain.bound);
        candidates.insert(name, domain.candidates);
        cables.insert(chain);
    }
    let mut votes = BTreeMap::new();
    let mut routes: Vec<_> = routes.into_iter().collect();
    routes.sort_unstable_by(|((a, _), _), ((b, _), _)| compare_paths(a, b));
    let empty_constraints = uninvoked();
    let empty_nets = BTreeMap::new();
    let (constraints, net_cables, objectives) = preferences
        .as_ref()
        .map_or((&empty_constraints, &empty_nets, &[][..]), |p| {
            (p.constraints, p.net_cables, p.objectives)
        });
    if let Some(preferences) = preferences.filter(|p| p.check_hard) {
        for (name, modes) in &candidates {
            if let Some(Err(error)) = preferences.select_cable(name, &components[name], modes)? {
                failures.record_cable(name, error);
                return Ok(Some(Component {
                    cables,
                    modes: Vec::new(),
                }));
            }
        }
    }
    for ((start, _), route) in routes {
        let ids: Vec<_> = route.iter().map(|chain| names[chain].clone()).collect();
        let result = passive_path_choices(
            &ids,
            &candidates,
            constraints,
            net_cables,
            preferences.map(|p| p.index),
            &components,
            objectives,
        );
        let choices = match result {
            Ok(Some(choices)) => choices,
            Ok(None) => return Ok(None),
            Err(error) => {
                if !error.is::<ConstraintRejection>()
                    && !error.is::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
                {
                    return Err(error);
                }
                let prefix = (failures.first_placement)(owner)
                    .context("grouped optical route has no placement")?;
                let first = join(&prefix, &start);
                if failures
                    .first
                    .as_ref()
                    .is_none_or(|(old, _)| compare_paths(&first, old).is_lt())
                {
                    // Indexed clauses are already in placed coordinates. Only
                    // the unaddressed template needs its error reworded.
                    let error = if preferences.is_some() {
                        error
                    } else {
                        let names: Vec<_> = ids.iter().map(|id| join(&prefix, id)).collect();
                        let candidates = ids
                            .iter()
                            .zip(&names)
                            .map(|(local, name)| (name.clone(), candidates[local].clone()))
                            .collect();
                        let components = ids
                            .iter()
                            .zip(&names)
                            .map(|(local, name)| (name.clone(), Arc::clone(&components[local])))
                            .collect();
                        let Err(error) = passive_path_choices(
                            &names,
                            &candidates,
                            constraints,
                            net_cables,
                            preferences.map(|p| p.index),
                            &components,
                            objectives,
                        ) else {
                            return Ok(None);
                        };
                        error
                    };
                    failures.first = Some((first, error));
                }
                return Ok(Some(Component {
                    cables,
                    modes: Vec::new(),
                }));
            }
        };
        votes.extend(choices);
    }
    let modes = names
        .into_iter()
        .map(|(chain, name)| {
            Ok((
                chain,
                votes
                    .remove(&name)
                    .context("grouped cable has no operating-mode vote")?,
            ))
        })
        .collect::<Result<_>>()?;
    Ok(Some(Component { cables, modes }))
}
