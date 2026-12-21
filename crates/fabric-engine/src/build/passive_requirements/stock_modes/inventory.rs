//! Reciprocal, wholly unaddressed route populations within shared terms.
use super::{super::DefaultModes, default_route, CableChoices, ModeSource, PhysicalComponent};
use crate::build::{
    least::join,
    wiring::{self, LanePath, Step},
    LocalCell,
};
use anyhow::{ensure, Context, Result};
use fabric_model::{normalized::TermKey, path_order::compare_paths};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Default)]
struct Witness {
    cells: Vec<LocalCell>,
    name: String,
}

impl Witness {
    fn below(&self, witness: &Self) -> Self {
        Self {
            cells: self.cells.iter().chain(&witness.cells).copied().collect(),
            name: join(&self.name, &witness.name),
        }
    }

    fn bytewise_key(&self) -> impl Iterator<Item = u8> + '_ {
        // All endpoint and cable names continue below the owner prefix.
        self.name.bytes().chain(std::iter::once(b'/'))
    }
}

#[derive(Clone, Default)]
struct Population {
    count: u128,
    natural: Witness,
    bytewise: Witness,
}

impl Population {
    fn one(witness: Witness) -> Self {
        Self {
            count: 1,
            natural: witness.clone(),
            bytewise: witness,
        }
    }

    fn add(&mut self, other: Self) -> Result<()> {
        if self.count == 0 || compare_paths(&other.natural.name, &self.natural.name).is_lt() {
            self.natural = other.natural;
        }
        if self.count == 0
            || other
                .bytewise
                .bytewise_key()
                .lt(self.bytewise.bytewise_key())
        {
            self.bytewise = other.bytewise;
        }
        self.count = self
            .count
            .checked_add(other.count)
            .context("stock route population overflow")?;
        Ok(())
    }

    fn below(&self, occurrences: &Self) -> Result<Self> {
        Ok(Self {
            count: occurrences
                .count
                .checked_mul(self.count)
                .context("stock route population overflow")?,
            natural: occurrences.natural.below(&self.natural),
            bytewise: occurrences.bytewise.below(&self.bytewise),
        })
    }
}

type Populations = BTreeMap<TermKey, Population>;

fn add_below(out: &mut Populations, below: &Populations, placements: &Population) -> Result<()> {
    for (&owner, count) in below {
        out.entry(owner)
            .or_default()
            .add(count.below(placements)?)?;
    }
    Ok(())
}

pub(super) struct Class {
    pub(super) copies: u64,
    natural: Vec<LanePath>,
    pub(super) bytewise: Vec<LanePath>,
    pub(super) grouped: bool,
    owner: TermKey,
    natural_depth: usize,
    bytewise_depth: usize,
}

impl Class {
    pub(super) fn witnesses(&self) -> impl Iterator<Item = &LanePath> {
        self.bytewise.iter().chain(&self.natural)
    }

    pub(super) fn retain_defaults(
        &self,
        source: &impl ModeSource,
        choices: &mut CableChoices,
    ) -> Result<()> {
        let mut modes = super::super::CableModes::new();
        let witnesses = [
            (self.bytewise_depth, &self.bytewise),
            (self.natural_depth, &self.natural),
        ];
        for (depth, paths) in witnesses {
            let cables: BTreeSet<_> = paths.iter().flat_map(LanePath::cables).collect();
            for chain in cables {
                let absolute = wiring::render_chain(source, source.root(), chain);
                let relative = wiring::render_chain(source, self.owner, &chain[depth..]);
                let mode = choices
                    .modes
                    .remove(&absolute)
                    .context("stock route has no selected installed mode")?;
                ensure!(
                    modes.get(&relative).is_none_or(|first| first == &mode),
                    "stock route witnesses differ at {absolute}"
                );
                modes.insert(relative, mode);
            }
        }
        choices.defaults.push(DefaultModes {
            term: self.owner,
            definition: source.definition(self.owner).to_owned(),
            modes,
        });
        Ok(())
    }
}

pub(super) fn prove(
    source: &impl ModeSource,
    counts: &BTreeMap<TermKey, u128>,
    used: &BTreeSet<Vec<LocalCell>>,
    placements_of: impl Fn(TermKey) -> Option<u128>,
    terminals_of: &mut impl FnMut(TermKey) -> Result<Option<usize>>,
) -> Result<Option<Vec<Class>>> {
    let covered = default_route::covered_prefixes(used.iter().map(Vec::as_slice));
    let mut proof = Proof {
        source,
        counts,
        covered,
        terminals_of,
        recipes: BTreeMap::new(),
        untouched: BTreeMap::new(),
    };
    let root = source.root();
    let Some(populations) = proof.below(root, &mut Vec::new(), used.len() as u128)? else {
        return Ok(None);
    };
    let mut addressed = BTreeMap::<_, u128>::new();
    for (prefix, &covered) in &proof.covered {
        let owner = *wiring::terms_along(source, root, prefix)
            .last()
            .expect("an installed prefix has a term");
        if populations.contains_key(&owner) && covered == counts[&owner] {
            *addressed.entry(owner).or_default() += 1;
        }
    }
    let mut accounted = used.len() as u128;
    let mut classes = Vec::with_capacity(populations.len());
    for (owner, population) in populations {
        // The ordinary type default can be applied before the sparse
        // placed choices only when every excluded occurrence already has
        // its complete cable set in the ordered selector.
        let total = population
            .count
            .checked_add(addressed.get(&owner).copied().unwrap_or(0))
            .context("stock route population overflow")?;
        if placements_of(owner) != Some(total) {
            return Ok(None);
        }
        let mut geometry = proof
            .recipes
            .remove(&owner)
            .context("installed route class has no geometry")?;
        accounted = accounted
            .checked_add(
                (geometry.cables.len() as u128)
                    .checked_mul(population.count)
                    .context("stock cable population overflow")?,
            )
            .context("stock cable population overflow")?;
        geometry.paths.iter_mut().for_each(super::orient_direct);
        let placed_paths = |prefix| {
            geometry
                .paths
                .iter()
                .map(|path| place(prefix, path))
                .collect()
        };
        let bytewise = placed_paths(&population.bytewise.cells);
        let natural = if population.natural.cells == population.bytewise.cells {
            Vec::new()
        } else {
            placed_paths(&population.natural.cells)
        };
        classes.push(Class {
            copies: population
                .count
                .try_into()
                .context("stock link population exceeds optical range")?,
            natural,
            bytewise,
            grouped: geometry.grouped,
            owner,
            natural_depth: population.natural.cells.len(),
            bytewise_depth: population.bytewise.cells.len(),
        });
    }
    Ok((accounted == counts[&root]).then_some(classes))
}

struct Proof<'a, S, F> {
    source: &'a S,
    counts: &'a BTreeMap<TermKey, u128>,
    covered: BTreeMap<&'a [LocalCell], u128>,
    terminals_of: &'a mut F,
    recipes: BTreeMap<TermKey, PhysicalComponent>,
    untouched: BTreeMap<TermKey, Option<Arc<Populations>>>,
}

impl<S: ModeSource, F: FnMut(TermKey) -> Result<Option<usize>>> Proof<'_, S, F> {
    fn below(
        &mut self,
        term: TermKey,
        chain: &mut Vec<LocalCell>,
        covered: u128,
    ) -> Result<Option<Populations>> {
        if covered == self.counts[&term] {
            return Ok(Some(BTreeMap::new()));
        }
        let mut grouped = BTreeMap::<_, Population>::new();
        let mut populations = BTreeMap::new();
        for index in 0..self.source.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = self.source.child(term, cell);
            let total = self.counts[&child];
            if total == 0 {
                continue;
            }
            chain.push(cell);
            let used = self.covered.get(chain.as_slice()).copied().unwrap_or(0);
            let at = Population::one(Witness {
                cells: vec![cell],
                name: self.source.render_cell(term, cell),
            });
            if used == 0 {
                grouped.entry(child).or_default().add(at)?;
            } else if used < total {
                let Some(nested) = self.below(child, chain, used)? else {
                    return Ok(None);
                };
                add_below(&mut populations, &nested, &at)?;
            } else if used > total {
                return Ok(None);
            }
            chain.pop();
        }
        Ok(self
            .compose_groups(&mut populations, grouped)?
            .then_some(populations))
    }

    fn compose_groups(
        &mut self,
        populations: &mut Populations,
        grouped: Populations,
    ) -> Result<bool> {
        for (term, group) in grouped {
            let Some(nested) = self.whole(term)? else {
                return Ok(false);
            };
            add_below(populations, &nested, &group)?;
        }
        Ok(true)
    }

    fn whole(&mut self, term: TermKey) -> Result<Option<Arc<Populations>>> {
        if let Some(cached) = self.untouched.get(&term) {
            return Ok(cached.clone());
        }
        let local = self.complete(term)?;
        self.untouched.insert(term, local.clone());
        Ok(local)
    }

    fn complete(&mut self, term: TermKey) -> Result<Option<Arc<Populations>>> {
        if self.source.cell_count(term) == 0 {
            return Ok(None);
        }
        let mut geometry = self.local_geometry(term, &BTreeSet::new())?;
        if !geometry.cables.is_empty() && self.close_occupied_children(term, &mut geometry)? {
            if let Some(populations) = self.compose_closures(term, &geometry.cables)? {
                self.recipes.insert(term, geometry);
                return Ok(Some(Arc::new(populations)));
            }
        }
        // A wholly untouched definition has no addressed cable prefixes.
        // Its local cell indexes are unrelated to the root's sparse selection.
        self.compose_closures(term, &BTreeSet::new())
            .map(|value| value.map(Arc::new))
    }

    /// Complete each touched child with reciprocal paths disjoint from
    /// the enclosing recipe. Keep the complement inside this recipe so
    /// a type default cannot change a child in a different placing context.
    fn close_occupied_children(
        &mut self,
        term: TermKey,
        geometry: &mut PhysicalComponent,
    ) -> Result<bool> {
        if geometry.cables.len() as u128 == self.counts[&term] {
            return Ok(true);
        }
        let mut occupied = BTreeMap::<_, u128>::new();
        for cable in &geometry.cables {
            *occupied.entry(cable[0]).or_default() += 1;
        }
        for (cell, used) in occupied {
            let child = self.source.child(term, cell);
            let Some(remaining) = self.counts[&child].checked_sub(used) else {
                return Ok(false);
            };
            if remaining == 0 {
                continue;
            }
            let reserved = geometry
                .cables
                .range(vec![cell]..)
                .take_while(|cable| cable.starts_with(&[cell]))
                .map(|cable| cable[1..].to_vec())
                .collect::<BTreeSet<_>>();
            let complement = self.local_geometry(child, &reserved)?;
            if complement.cables.len() as u128 != remaining
                || !complement.cables.is_disjoint(&reserved)
            {
                return Ok(false);
            }
            geometry
                .paths
                .extend(complement.paths.iter().map(|path| place(&[cell], path)));
            geometry.cables.extend(
                complement
                    .cables
                    .into_iter()
                    .map(|cable| std::iter::once(cell).chain(cable).collect()),
            );
            geometry.grouped |= complement.grouped;
        }
        Ok(true)
    }

    /// A local component and an untouched child have disjoint physical cables.
    /// A child consumed by the local components has no separate recipe here.
    fn compose_closures(
        &mut self,
        term: TermKey,
        local_cables: &BTreeSet<Vec<LocalCell>>,
    ) -> Result<Option<Populations>> {
        let mut populations = BTreeMap::new();
        if !local_cables.is_empty() {
            populations.insert(term, Population::one(Witness::default()));
        }
        if local_cables.len() as u128 == self.counts[&term] {
            return Ok(Some(populations));
        }

        let mut local_by_cell = BTreeMap::<LocalCell, u128>::new();
        for cable in local_cables {
            *local_by_cell.entry(cable[0]).or_default() += 1;
        }
        let mut grouped = BTreeMap::<TermKey, Population>::new();
        for index in 0..self.source.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = self.source.child(term, cell);
            let cables = self.counts[&child];
            let local = local_by_cell.get(&cell).copied().unwrap_or(0);
            if local == cables {
                continue;
            }
            if local != 0 {
                // A child's residual cables depend on this enclosing route.
                // Its ordinary whole-type recipe cannot account for them.
                return Ok(None);
            }
            grouped
                .entry(child)
                .or_default()
                .add(Population::one(Witness {
                    cells: vec![cell],
                    name: self.source.render_cell(term, cell),
                }))?;
        }
        Ok(self
            .compose_groups(&mut populations, grouped)?
            .then_some(populations))
    }

    /// Discover the reciprocal components witnessed by this term's contacts.
    /// The same local wires and geometry serve every placement.
    fn local_geometry(
        &mut self,
        term: TermKey,
        reserved: &BTreeSet<Vec<LocalCell>>,
    ) -> Result<PhysicalComponent> {
        let available = self.counts[&term] - reserved.len() as u128;
        let covered = default_route::covered_prefixes(reserved.iter().map(Vec::as_slice));
        let seed = default_route::first_seed(self.source, term, self.counts, &covered)?;
        let mut geometry =
            super::installed_component(self.source, term, &seed, reserved, self.terminals_of)?
                .unwrap_or_else(|| PhysicalComponent {
                    paths: Vec::new(),
                    cables: BTreeSet::new(),
                    grouped: false,
                });
        if geometry.cables.len() as u128 == available {
            return Ok(geometry);
        }

        let initial_paths = geometry.paths.len();
        let initial_cables = geometry.cables.clone();
        let mut local_seed = false;
        let mut grouped_contacts = false;
        let mut covered = (!reserved.is_empty()).then(|| {
            reserved
                .iter()
                .chain(&geometry.cables)
                .cloned()
                .collect::<BTreeSet<_>>()
        });

        default_route::owned_routes::visit_cross_owner_contacts(self.source, term, |seed, _| {
            if initial_cables.contains(seed) {
                local_seed = true;
            }
            let claimed = covered.as_ref().unwrap_or(&geometry.cables);
            if !claimed.contains(seed) {
                if let Some(component) =
                    super::installed_component(self.source, term, seed, claimed, self.terminals_of)?
                {
                    if let Some(covered) = &mut covered {
                        covered.extend(component.cables.iter().cloned());
                    }
                    geometry.cables.extend(component.cables);
                    geometry.paths.extend(component.paths);
                    grouped_contacts |= component.grouped;
                }
            }
            Ok(())
        })?;

        if !local_seed && (geometry.cables.len() as u128) < available {
            // The initial path alone may close in a child. A partial recipe
            // can keep it here only if a term-local contact witnesses it.
            geometry.paths.drain(..initial_paths);
            geometry
                .cables
                .retain(|cable| !initial_cables.contains(cable));
            geometry.grouped = grouped_contacts;
        } else {
            geometry.grouped |= grouped_contacts;
        }
        Ok(geometry)
    }
}

fn place(prefix: &[LocalCell], path: &LanePath) -> LanePath {
    let mut path = path.clone();
    let place = |chain: &mut Vec<LocalCell>| {
        chain.splice(..0, prefix.iter().copied());
    };
    place(&mut path.start.chain);
    place(&mut path.end.chain);
    for step in &mut path.steps {
        match step {
            Step::Segment { cable, .. } => place(cable),
            Step::Crossing { panel, .. } => place(panel),
        }
    }
    path
}
