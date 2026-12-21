//! Closed default paths shared by all untouched copies of a term.
use super::{complete_path, first_seed, grouped_lanes, owned_routes, Defaults, LocalDefaults};
use crate::build::{
    passive_requirements::{cable_domain, direct_cable_shape, CableModes, Mates},
    wiring::{self, LanePath, Step, WireSource},
    LocalCell,
};
use crate::{
    verilog::BoundComponents,
    verilog_constraints::{passive_path_choices, CableModeConstraints, ConfiguredCable},
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::ConstraintSet,
    specification::{BoundSpecification, ComponentKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// The paths of named cables are sparse. Record just the child edges they
/// touch, with the number of cables removed below each edge.
#[derive(Clone, Default)]
pub(super) struct Covered {
    cables: u128,
    children: BTreeMap<LocalCell, Self>,
}

impl Covered {
    pub(super) fn add(&mut self, chain: &[LocalCell]) {
        let mut at = self;
        at.cables += 1;
        for &cell in chain {
            at = at.children.entry(cell).or_default();
            at.cables += 1;
        }
    }

    pub(super) fn contains(&self, chain: &[LocalCell]) -> bool {
        let mut at = self;
        for cell in chain {
            let Some(child) = at.children.get(cell) else {
                return false;
            };
            at = child;
        }
        at.cables != 0
    }
}

pub(super) fn prove(
    source: &impl WireSource,
    scope: TermKey,
    counts: &BTreeMap<TermKey, u128>,
    named: &BTreeSet<&[LocalCell]>,
    constraints: &ConstraintSet,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    include_closed_cables: bool,
    bundled_contacts: bool,
    first_placement: Option<&dyn Fn(TermKey) -> Option<String>>,
) -> Result<Option<Defaults>> {
    let mut occupied = Covered::default();
    for chain in named {
        occupied.add(chain);
    }
    let mut plan = Planner {
        source,
        counts,
        bound_of,
        include_closed_cables,
        bundled_contacts,
        unconstrained: ConstraintSet {
            obligations: Vec::new(),
            ..constraints.clone()
        },
        children: BTreeMap::new(),
        closed: BTreeMap::new(),
        recipes: BTreeMap::new(),
        failures: first_placement.map(|first_placement| grouped_lanes::Failures {
            first_placement,
            first: None,
            cable: None,
        }),
    };
    let Some(local) = plan.unmentioned(scope, &occupied)? else {
        return Ok(None);
    };
    if let Some((first, error)) = plan.failures.and_then(|failures| failures.first) {
        return Ok(Some(Defaults::Rejected(first, error)));
    }
    if plan.recipes.is_empty() && local.is_empty() {
        return Ok(None);
    }
    Ok(Some(Defaults::Composed {
        terms: plan.recipes,
        local,
    }))
}

struct Planner<'a, S, F> {
    source: &'a S,
    counts: &'a BTreeMap<TermKey, u128>,
    bound_of: &'a mut F,
    include_closed_cables: bool,
    bundled_contacts: bool,
    unconstrained: ConstraintSet,
    children: BTreeMap<TermKey, BTreeMap<TermKey, usize>>,
    closed: BTreeMap<TermKey, bool>,
    recipes: BTreeMap<TermKey, CableModes>,
    failures: Option<grouped_lanes::Failures<'a>>,
}

impl<S, F> Planner<'_, S, F>
where
    S: WireSource,
    F: FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
{
    fn child_populations(&mut self, term: TermKey) -> &BTreeMap<TermKey, usize> {
        self.children.entry(term).or_insert_with(|| {
            let mut children = BTreeMap::new();
            for index in 0..self.source.cell_count(term) {
                let child = self.source.child(term, LocalCell(index as u32));
                if self.counts[&child] != 0 {
                    *children.entry(child).or_default() += 1;
                }
            }
            children
        })
    }

    fn unmentioned(&mut self, term: TermKey, occupied: &Covered) -> Result<Option<LocalDefaults>> {
        let total = self.counts[&term];
        ensure!(
            occupied.cables <= total,
            "named passive paths exceed the local cable count"
        );
        if occupied.cables == total {
            return Ok(Some(LocalDefaults::default()));
        }
        if occupied.cables == 0 {
            return Ok(self.all_closed(term)?.then(LocalDefaults::default));
        }
        self.compose(term, occupied)
    }

    fn compose(&mut self, term: TermKey, occupied: &Covered) -> Result<Option<LocalDefaults>> {
        let mut extended = self.include_closed_cables.then(|| occupied.clone());
        let mut local = LocalDefaults::default();
        if let Some(covered) = &mut extended {
            for index in 0..self.source.cell_count(term) {
                let cell = LocalCell(index as u32);
                let child = self.source.child(term, cell);
                if covered.contains(&[cell])
                    || self.source.kind(child)? != Some(ComponentKind::Cable)
                {
                    continue;
                }
                if let Some(default) = self.closed_cable_mode(term, &[cell])? {
                    covered.add(&[cell]);
                    local.closed_cables.push((vec![cell], default));
                }
            }
        }

        let covered = extended.as_ref().unwrap_or(occupied);
        let nested = if let Some(nested) = self.closed_children(term, covered)? {
            nested
        } else {
            // Debit only whole routes before retrying child coverage.
            let mut covered = extended.unwrap_or_else(|| occupied.clone());
            let before = covered.cables;
            let owned = owned_routes::add(
                self.source,
                term,
                &mut covered,
                self.bound_of,
                self.failures.as_mut(),
                self.bundled_contacts,
            )?;
            local.paths = owned.paths;
            local.closed_cables.extend(owned.closed_cables);
            local.incompatible.extend(owned.incompatible);
            if covered.cables == before {
                return Ok(None);
            }
            let Some(nested) = self.closed_children(term, &covered)? else {
                return Ok(None);
            };
            nested
        };
        local.paths.extend(nested.paths);
        local.closed_cables.extend(nested.closed_cables);
        local.incompatible.extend(nested.incompatible);
        Ok(Some(local))
    }

    fn closed_children(
        &mut self,
        term: TermKey,
        occupied: &Covered,
    ) -> Result<Option<LocalDefaults>> {
        // The untouched population is a difference of counts, not a traversal
        // of its placements. Follow just the explicitly addressed child edges.
        let mut untouched = self.child_populations(term).clone();
        let mut local = LocalDefaults::default();
        for (&cell, under) in &occupied.children {
            let child = self.source.child(term, cell);
            let left = untouched
                .get_mut(&child)
                .context("named passive child has no cables")?;
            *left = left
                .checked_sub(1)
                .context("named passive child population exceeds term")?;
            let Some(nested) = self.unmentioned(child, under)? else {
                return Ok(None);
            };
            local
                .paths
                .extend(nested.paths.into_iter().map(|path| place(cell, path)));
            for (mut chain, mode) in nested.closed_cables {
                chain.insert(0, cell);
                local.closed_cables.push((chain, mode));
            }
            for mut chain in nested.incompatible {
                chain.insert(0, cell);
                local.incompatible.push(chain);
            }
        }
        for (child, count) in untouched {
            if count > 0 && !self.all_closed(child)? {
                return Ok(None);
            }
        }
        Ok(Some(local))
    }

    fn all_closed(&mut self, term: TermKey) -> Result<bool> {
        if let Some(&known) = self.closed.get(&term) {
            return Ok(known);
        }
        let closed = self.prove_type(term)?;
        self.closed.insert(term, closed);
        Ok(closed)
    }

    fn prove_type(&mut self, term: TermKey) -> Result<bool> {
        if self.source.kind(term)? == Some(ComponentKind::Cable) {
            return Ok(false);
        }
        let seed = first_seed(self.source, term, self.counts, &BTreeMap::new())?;
        let count = self.counts[&term];
        if self.include_closed_cables && count == 1 {
            let cable = *wiring::terms_along(self.source, term, &seed)
                .last()
                .context("an untouched assembly has no term")?;
            if (self.bound_of)(cable)?
                .is_some_and(|bound| crate::verilog_harness::is_harness(&bound))
            {
                let Some(mode) = self.closed_cable_mode(term, &seed)? else {
                    return Ok(false);
                };
                return self.record(
                    term,
                    LocalDefaults {
                        closed_cables: vec![(seed, mode)],
                        ..LocalDefaults::default()
                    },
                );
            }
        }
        if let Some((path, unresolved)) = complete_path(
            self.source,
            term,
            "",
            &seed,
            count,
            &BTreeSet::new(),
            self.bound_of,
        )? {
            return if unresolved && count > 1 {
                self.record(
                    term,
                    LocalDefaults {
                        paths: vec![path],
                        ..LocalDefaults::default()
                    },
                )
            } else {
                Ok(true)
            };
        }
        let Some(local) = self.compose(term, &Covered::default())? else {
            return Ok(false);
        };
        self.record(term, local)
    }

    fn closed_cable_mode(
        &mut self,
        term: TermKey,
        chain: &[LocalCell],
    ) -> Result<Option<ConfiguredCable>> {
        let cable = *wiring::terms_along(self.source, term, chain)
            .last()
            .context("an untouched cable has no term")?;
        let Some(bound) = (self.bound_of)(cable)? else {
            return Ok(None);
        };
        if !direct_cable_shape(self.source, cable, &bound)? {
            return Ok(None);
        }
        let name = wiring::render_chain(self.source, term, chain);
        let Some(domain) = cable_domain(
            self.source,
            term,
            chain,
            &name,
            Mates::ClosedDeviceMates,
            self.bound_of,
        )?
        else {
            return Ok(None);
        };
        Ok(Some(
            CableModeConstraints::new(&self.unconstrained, &[]).select_with(
                &name,
                &domain.candidates,
                &BTreeMap::new(),
                None,
            )?,
        ))
    }

    fn record(&mut self, term: TermKey, local: LocalDefaults) -> Result<bool> {
        // An unaddressed child type may have several placements. Leave the
        // first concrete failure to the proof that can name those placements.
        if !local.incompatible.is_empty() {
            return Ok(false);
        }
        let mut recipe = CableModes::new();
        for (chain, mode) in local.closed_cables {
            let name = wiring::render_chain(self.source, term, &chain);
            if recipe.insert(name, mode).is_some() {
                return Ok(false);
            }
        }
        for path in local.paths {
            let mut components = BoundComponents::new();
            let mut candidates = BTreeMap::new();
            let mut names = Vec::new();
            for chain in path.cables() {
                let name = wiring::render_chain(self.source, term, chain);
                let Some(domain) = cable_domain(
                    self.source,
                    term,
                    chain,
                    &name,
                    Mates::PassiveRoute,
                    self.bound_of,
                )?
                else {
                    return Ok(false);
                };
                components.insert(name.clone(), domain.bound);
                candidates.insert(name.clone(), domain.candidates);
                names.push(name);
            }
            let Ok(Some(modes)) = passive_path_choices(
                &names,
                &candidates,
                &self.unconstrained,
                &BTreeMap::new(),
                None,
                &components,
                &[],
            ) else {
                return Ok(false);
            };
            for (name, mode) in modes {
                if recipe.insert(name, mode).is_some() {
                    return Ok(false);
                }
            }
        }
        if !recipe.is_empty() {
            self.recipes.insert(term, recipe);
        }
        Ok(true)
    }
}

fn place(cell: LocalCell, mut path: LanePath) -> LanePath {
    path.start.chain.insert(0, cell);
    path.end.chain.insert(0, cell);
    for step in &mut path.steps {
        match step {
            Step::Segment { cable, .. } => cable.insert(0, cell),
            Step::Crossing { panel, .. } => panel.insert(0, cell),
        }
    }
    path
}
