//! Collect the route parts a typed lane walk has already resolved. Each owning placement
//! records its selected local cells once, regardless of the number of lanes that use them.

use super::{
    build_route_tables, render_chain, Expander, Found, LocalCell, ModelSource, Placed, RouteTables,
    Routes,
};
use crate::build::wiring::{Step, Structure};
use anyhow::Result;
use std::collections::BTreeMap;

use super::witnessed_paths::{PathWitnesses, WitnessedRoutes};

type Placements<T> = BTreeMap<Vec<LocalCell>, BTreeMap<LocalCell, T>>;

#[derive(Default)]
pub(crate) struct RouteSelection {
    cables: Placements<usize>,
    panels: Placements<()>,
    cable_count: usize,
    paths: Option<PathWitnesses>,
}

impl RouteSelection {
    pub(crate) fn retain_witnesses(&mut self) {
        self.paths = Some(PathWitnesses::default());
    }

    pub(crate) fn observe_complete(&mut self, path: &crate::build::wiring::LanePath) {
        if let Some(paths) = &mut self.paths {
            paths.record(path, |chain| {
                let (&cell, parent) = chain.split_last()?;
                self.cables.get(parent)?.get(&cell).copied()
            });
        }
    }

    /// Returns true the first time this placement is selected.
    pub(crate) fn remember(&mut self, step: &Step) -> bool {
        match step {
            Step::Segment { cable, .. } => {
                if remember_part(&mut self.cables, cable, self.cable_count) {
                    self.cable_count += 1;
                    true
                } else {
                    false
                }
            }
            Step::Crossing { panel, .. } => remember_part(&mut self.panels, panel, ()),
        }
    }

    /// Two different typed placements can share a spelling in unvalidated input. Decline that
    /// case so the caller can retain the original selection order and its diagnostics.
    pub(crate) fn finish(self, src: &ModelSource<'_>) -> Option<SelectedParts> {
        let ex = Expander {
            src,
            root: src.root(),
        };
        let (ordinals, cables) = render(&ex, self.cables)?.into_iter().unzip();
        let panels: Vec<_> = render(&ex, self.panels)?
            .into_iter()
            .map(|(_, placed)| placed)
            .collect();
        let panel_paths = panels.iter().map(|part| part.path.clone()).collect();
        Some(SelectedParts(
            Found {
                cables,
                panels,
                panel_paths,
                parts: Vec::new(),
                internal_contacts: Vec::new(),
            },
            self.paths
                .map(|paths| WitnessedRoutes::new(paths, ordinals)),
        ))
    }
}

pub(crate) struct SelectedParts(Found, Option<WitnessedRoutes>);

impl SelectedParts {
    pub(crate) fn expand(self, src: &ModelSource<'_>) -> Result<Routes> {
        let ex = Expander {
            src,
            root: src.root(),
        };
        build_route_tables(
            src.model,
            &ex,
            self.0,
            true,
            RouteTables::Isolation,
            self.1.as_ref(),
        )
    }
}

fn remember_part<T>(placements: &mut Placements<T>, chain: &[LocalCell], value: T) -> bool {
    use std::collections::btree_map::Entry;
    let (&cell, parent) = chain
        .split_last()
        .expect("a route part has a placing scope");
    if let Some(cells) = placements.get_mut(parent) {
        if let Entry::Vacant(slot) = cells.entry(cell) {
            slot.insert(value);
            return true;
        }
        return false;
    }
    placements.insert(parent.to_vec(), BTreeMap::from([(cell, value)]));
    true
}

fn render<T>(ex: &Expander<'_>, placements: Placements<T>) -> Option<Vec<(T, Placed)>> {
    let mut parts = Vec::new();
    for (parent, cells) in placements {
        let term = ex.term_of(&parent);
        let prefix = render_chain(ex.src, ex.root, &parent);
        for (cell, ordinal) in cells {
            let mut path = prefix.clone();
            if !parent.is_empty() {
                path.push('/');
            }
            path.push_str(&ex.src.render_cell(term, cell));
            let mut chain = parent.clone();
            chain.push(cell);
            parts.push((ordinal, Placed { path, chain }));
        }
    }
    parts.sort_unstable_by(|a, b| a.1.path.cmp(&b.1.path));
    parts
        .windows(2)
        .all(|pair| pair[0].1.path != pair[1].1.path)
        .then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::internal::LocalPin;
    use fabric_model::normalized::{Cell, Model, TermKey};
    use std::collections::BTreeSet;

    #[test]
    fn a_repeated_lane_shares_one_part_but_a_spelling_collision_declines() {
        let cell = |name: &str, child| Cell {
            name: name.to_owned(),
            child: TermKey(child),
            specification: None,
            original_module: String::new(),
            source: String::new(),
        };
        let model = Model {
            cells: BTreeMap::from([
                (
                    TermKey(0),
                    vec![cell("wrapper/panel", 2), cell("wrapper", 1)],
                ),
                (TermKey(1), vec![cell("panel", 2)]),
            ]),
            root: TermKey(0),
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root_facts: BTreeMap::new(),
            present: BTreeSet::new(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        let source = ModelSource::new(&model, &model);
        let crossing = |panel, pin| Step::Crossing {
            panel,
            from: LocalPin(pin),
            to: LocalPin(pin + 1),
        };
        let direct = vec![LocalCell(0)];
        let nested = vec![LocalCell(1), LocalCell(0)];
        let mut selection = RouteSelection::default();
        assert!(selection.remember(&crossing(direct.clone(), 0)));
        assert!(!selection.remember(&crossing(direct.clone(), 2)));
        let selected = selection.finish(&source).unwrap();
        let [panel] = selected.0.panels.as_slice() else {
            panic!("both lanes traverse the same placed panel");
        };
        assert_eq!(panel.path, "wrapper/panel");
        assert_eq!(panel.chain, direct);

        let mut selection = RouteSelection::default();
        assert!(selection.remember(&crossing(direct, 0)));
        assert!(selection.remember(&crossing(nested, 0)));
        assert!(selection.finish(&source).is_none());
    }
}
