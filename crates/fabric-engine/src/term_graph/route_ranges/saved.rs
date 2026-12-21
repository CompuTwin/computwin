use super::{
    base_term, check_row, CableRow, ClassifiedRoutes, Model, Range, Refusal, RouteRows, Routes,
    TermKey,
};
use crate::model_store::StoredModel;
use crate::term_graph::{
    chains::{ClosedFamilies, ClosedHop, ClosedRoute},
    derive::compact_closed_families_of,
};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

#[path = "points.rs"]
mod points;

/// A saved model's compact route families and the cable rows they can cross. The index holds
/// ordinals into the families, so looking up an owning row never expands a family or the model.
pub struct SavedRouteRanges {
    stored: Arc<StoredModel>,
    families: BTreeMap<TermKey, ClosedFamilies>,
    index: HopIndex,
}

impl SavedRouteRanges {
    pub fn read(stored: Arc<StoredModel>) -> Result<Self> {
        let families = compact_closed_families_of(&stored)?;
        let index = HopIndex::new(&stored.model, &families);
        Ok(Self {
            stored,
            families,
            index,
        })
    }

    /// Classify the placements of a row and find the other cable rows its routes can cross.
    pub fn classify(&self, term: TermKey, row: &str) -> ClassifiedRoutes {
        self.index
            .classify(&self.stored.model, term, row, |closing, family| {
                self.families[&closing].get(family)
            })
    }

    /// Whether every candidate family for this cable row closes inside the
    /// row's own term. Descendant endpoints then share the owner's placement
    /// prefix and have the same relative names throughout each route class.
    pub fn classify_with_locality(
        &self,
        term: TermKey,
        row: &str,
    ) -> std::result::Result<(Vec<Range>, RouteRows, bool), Refusal> {
        let model = &self.stored.model;
        let mut local = model.context_overrides.is_empty()
            && model.placement_overrides.is_empty()
            && model.variant_contexts.is_empty();
        let (ranges, rows) = self.index.classify(model, term, row, |closing, family| {
            local &= closing == term;
            self.families[&closing].get(family)
        })?;
        Ok((ranges, rows, local))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    closing: TermKey,
    family: usize,
    hop: usize,
}

type Bounds = Option<(i64, i64)>;

#[derive(Default)]
struct HopIndex {
    exact: HashMap<(TermKey, TermKey, i64), Vec<Entry>>,
    by_owner: HashMap<(TermKey, TermKey), Vec<(Bounds, Entry)>>,
    unknown_owner: HashMap<TermKey, Vec<(Bounds, Entry)>>,
}

impl HopIndex {
    fn new(model: &Model, families: &BTreeMap<TermKey, ClosedFamilies>) -> Self {
        let mut index = Self::default();
        for (&closing, list) in families {
            index.add_families(model, closing, list.iter());
        }
        index
    }

    fn add_families<'a>(
        &mut self,
        model: &Model,
        closing: TermKey,
        list: impl Iterator<Item = ClosedRoute<'a>>,
    ) {
        for (family, route) in list.enumerate() {
            for (hop, geometry) in route.hops().enumerate() {
                self.insert(
                    model,
                    Entry {
                        closing,
                        family,
                        hop,
                    },
                    route.dim(),
                    geometry,
                );
            }
        }
    }

    fn classify<'a>(
        &self,
        model: &Model,
        term: TermKey,
        row: &str,
        mut get: impl FnMut(TermKey, usize) -> ClosedRoute<'a>,
    ) -> ClassifiedRoutes {
        let cable_row = check_row(model, term, row)?;
        let mut routes = Routes::default();
        let mut entries = self.entries(&cable_row);
        // Merge the candidate buckets in the old order, including the first refusal.
        entries.sort_unstable();
        for family_hops in entries.chunk_by(|a, b| a.closing == b.closing && a.family == b.family) {
            let first = family_hops[0];
            let family = get(first.closing, first.family);
            let hops = family_hops
                .iter()
                .map(|entry| (entry.hop, family.hop(entry.hop)));
            routes.add(model, first.closing, family, hops, cable_row.index, true)?;
        }
        Ok(routes.finish(model, term, row, cable_row))
    }

    fn insert(&mut self, model: &Model, entry: Entry, dim: &[u64], hop: ClosedHop<'_>) {
        let (part, cable) = hop.kind();
        let Some(last) = hop.depth().checked_sub(1).filter(|_| cable) else {
            return;
        };
        let part = base_term(model, part);
        let bounds = match hop.column_bounds(last, dim) {
            Ok(Some(bounds)) => Some(bounds),
            Ok(None) => return,
            Err(_) => None,
        };
        let mut add = |owner| match bounds {
            Some((low, high)) if low == high => {
                self.exact
                    .entry((owner, part, low))
                    .or_default()
                    .push(entry);
            }
            _ => self
                .by_owner
                .entry((owner, part))
                .or_default()
                .push((bounds, entry)),
        };
        match owners(model, entry.closing, last, dim, hop) {
            Owners::None => {}
            Owners::One(owner) => add(owner),
            Owners::Many(owners) => owners.into_iter().for_each(add),
            Owners::Unknown => self
                .unknown_owner
                .entry(part)
                .or_default()
                .push((bounds, entry)),
        }
    }

    fn entries(&self, row: &CableRow) -> Vec<Entry> {
        let exact = self.exact.get(&(row.owner, row.part, row.index));
        let flexible = self.by_owner.get(&(row.owner, row.part));
        let unknown = self.unknown_owner.get(&row.part);
        exact
            .into_iter()
            .flatten()
            .copied()
            .chain(
                flexible
                    .into_iter()
                    .chain(unknown)
                    .flatten()
                    .filter_map(|&(bounds, entry)| {
                        bounds
                            .is_none_or(|(low, high)| (low..=high).contains(&row.index))
                            .then_some(entry)
                    }),
            )
            .collect()
    }
}

/// Possible owner term types of a cable hop's parent. Bounds on each component are independent,
/// just as in CableRow's membership test. On arithmetic failure the old test admits all owners.
enum Owners {
    None,
    One(TermKey),
    Many(BTreeSet<TermKey>),
    Unknown,
}

fn owners(model: &Model, closing: TermKey, last: usize, dim: &[u64], hop: ClosedHop<'_>) -> Owners {
    let mut parents = Owners::One(base_term(model, closing));
    for component in 0..last {
        let (low, high) = match hop.column_bounds(component, dim) {
            Ok(Some(bounds)) => bounds,
            Ok(None) => return Owners::None,
            Err(_) => return Owners::Unknown,
        };
        let Ok(first) = usize::try_from(low.max(0)) else {
            return Owners::Unknown;
        };
        let Ok(end) = usize::try_from(high) else {
            return if high < 0 {
                Owners::None
            } else {
                Owners::Unknown
            };
        };
        let children = |parent| {
            let cells = model.cells_of(parent);
            first..end.saturating_add(1).min(cells.len())
        };
        if let Owners::One(parent) = parents {
            if first == end {
                let Some(cell) = model.cells_of(parent).get(first) else {
                    return Owners::None;
                };
                parents = Owners::One(base_term(model, cell.child));
                continue;
            }
        }
        let mut next = BTreeSet::new();
        let mut add = |parent| {
            let cells = model.cells_of(parent);
            next.extend(children(parent).map(|index| base_term(model, cells[index].child)));
        };
        match parents {
            Owners::One(parent) => add(parent),
            Owners::Many(parents) => parents.into_iter().for_each(add),
            Owners::None | Owners::Unknown => unreachable!("no resolved parent"),
        }
        parents = match next.len() {
            0 => return Owners::None,
            1 => Owners::One(next.first().copied().unwrap()),
            _ => Owners::Many(next),
        };
    }
    parents
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::route_ranges::{
        tests::{family, route_fixture},
        ClosedFamily, Refusal,
    };

    fn index(model: &Model, families: &BTreeMap<TermKey, Vec<ClosedFamily>>) -> HopIndex {
        let mut index = HopIndex::default();
        for (&closing, list) in families {
            index.add_families(model, closing, list.iter().map(ClosedRoute::Affine));
        }
        index
    }

    #[test]
    fn indexed_rows_agree_with_explicit_mixed_geometry_and_duplicates() {
        let mut model = route_fixture();
        let root = model.root;
        let owner = TermKey(1);
        let placement = model.cells_of(root)[0].clone();
        let exit = model.cells_of(owner)[0].clone();
        model.cells.insert(
            root,
            (0..4)
                .map(|i| {
                    let mut cell = placement.clone();
                    cell.name = format!("selected[{i}]");
                    cell
                })
                .chain(["east", "west"].into_iter().map(|name| {
                    let mut cell = exit.clone();
                    cell.name = name.into();
                    cell
                }))
                .collect(),
        );

        let with_exit = |mut route: ClosedFamily, ordinal| {
            let dim = route.dim.clone();
            route
                .hops
                .push(family(dim, 4, &[(ordinal, &[0])]).hops.remove(0));
            route
        };
        let east = with_exit(family(vec![1], 4, &[(0, &[0]), (0, &[0])]), 4);
        let repeated_east = with_exit(family(vec![2], 4, &[(1, &[2]), (0, &[3])]), 4);
        let west = with_exit(family(vec![1], 4, &[(2, &[0]), (0, &[0])]), 5);
        let families = BTreeMap::from([(root, vec![east.clone(), east, repeated_east, west])]);
        let indexed = index(&model, &families);
        let classify = |row: &str| {
            indexed
                .classify(&model, owner, row, |term, id| {
                    ClosedRoute::Affine(&families[&term][id])
                })
                .unwrap()
        };

        // The four flat placements of lane[0] use east, east, west, and no route. The
        // duplicated family still gives one east route class. Lane[3] reaches only
        // selected[3] and there is no hit at lane[1], an interior affine bound hole.
        let (first, owners) = classify("lane[0]");
        let spans = |ranges: Vec<super::super::Range>| {
            ranges
                .into_iter()
                .map(|range| (range.start, range.len))
                .collect::<Vec<_>>()
        };
        assert_eq!(spans(first), [(0, 2), (2, 1), (3, 1)]);
        assert_eq!(spans(classify("lane[3]").0), [(0, 3), (3, 1)]);
        assert_eq!(
            classify("lane[1]"),
            (
                vec![super::super::Range {
                    start: 0,
                    len: 4,
                    signature: 0
                }],
                BTreeSet::new()
            )
        );
        assert_eq!(
            owners,
            BTreeSet::from([
                (root, "east".to_owned()),
                (root, "west".to_owned()),
                (owner, "lane[0]".to_owned()),
                (owner, "lane[3]".to_owned()),
            ])
        );
        for n in 0..8 {
            let row = format!("lane[{n}]");
            assert_eq!(
                Ok(classify(&row)),
                super::super::flat_route_routes(&model, &families, owner, &row, true)
            );
        }
    }

    #[test]
    fn merged_index_preserves_the_first_related_diagnostic() {
        let model = route_fixture();
        let root = model.root;
        let unrelated = family(vec![2, 2, 2], 4, &[(1, &[0, 0, 0]), (0, &[1, 1, 1])]);
        let mixed = family(vec![2], 4, &[(0, &[1]), (0, &[0])]);
        let nonbox = family(vec![2, 2, 2], 4, &[(0, &[0, 0, 0]), (0, &[1, 1, 1])]);
        for (first, second, expected) in [
            (mixed.clone(), nonbox.clone(), Refusal::Mixed),
            (nonbox, mixed, Refusal::NotBox("0: 3:1+1+1".into())),
        ] {
            let families = BTreeMap::from([(root, vec![unrelated.clone(), first, second])]);
            let indexed = index(&model, &families);
            let result = indexed.classify(&model, TermKey(1), "lane[0]", |term, id| {
                ClosedRoute::Affine(&families[&term][id])
            });
            assert_eq!(result, Err(expected));
        }
    }
}
