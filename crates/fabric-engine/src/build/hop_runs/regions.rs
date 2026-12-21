//! Close repeated wiring in the coordinate system of a connected component.
//! The physical site map belongs to the placement. Directional link identities
//! participate in equality of the component program.

use super::{ClassRun, Lane, Loc, LocalClass, RunPart};
use crate::build::graph_fabric::Union;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

struct Patterns<T> {
    ids: HashMap<Arc<[T]>, usize>,
    rows: Vec<Arc<[T]>>,
}

impl<T> Default for Patterns<T> {
    fn default() -> Self {
        Self {
            ids: HashMap::new(),
            rows: Vec::new(),
        }
    }
}

impl<T: Eq + Hash> Patterns<T> {
    fn intern(&mut self, row: Vec<T>) -> usize {
        if let Some(&id) = self.ids.get(row.as_slice()) {
            return id;
        }
        let id = self.rows.len();
        let row: Arc<[_]> = row.into();
        self.rows.push(Arc::clone(&row));
        self.ids.insert(row, id);
        id
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct Word {
    center: u32,
    peers: usize,
    labels: usize,
    center_first: bool,
}

#[derive(Clone, Copy)]
struct Placement {
    word: Word,
    peer_base: u32,
}

#[derive(Clone, Copy)]
struct Recipe {
    offset: [i64; 2],
    peers: usize,
    labels: usize,
    center_first: bool,
}

type RelativeRange = (u32, u32, u64, Loc, Loc);

#[derive(Default)]
pub(super) struct Words {
    recipes: HashMap<RelativeRange, Option<Recipe>>,
    offsets: Patterns<i64>,
    labels: Patterns<(u32, u32)>,
    placed: Vec<Placement>,
}

impl Words {
    /// A range can describe several lanes with one common hub. The first
    /// occurrence establishes its pattern, subsequent occurrences supply bases.
    pub(super) fn record(
        &mut self,
        (pa, pb, len): (u32, u32, u64),
        a: Loc,
        b: Loc,
        lanes: &[Lane],
        sites: impl Fn(u64) -> (i64, i64),
    ) -> bool {
        let key = (pa, pb, len, Loc { base: 0, ..a }, Loc { base: 0, ..b });
        let recipe = if let Some(recipe) = self.recipes.get(&key) {
            *recipe
        } else {
            let recipe = self.recipe(len, (a.base, b.base), lanes, sites);
            self.recipes.insert(key, recipe);
            recipe
        };
        let Some(recipe) = recipe else { return false };
        let x = (a.base as i64 + recipe.offset[0]) as u32;
        let y = (b.base as i64 + recipe.offset[1]) as u32;
        let (center, peer_base) = if recipe.center_first { (x, y) } else { (y, x) };
        self.placed.push(Placement {
            word: Word {
                center,
                peers: recipe.peers,
                labels: recipe.labels,
                center_first: recipe.center_first,
            },
            peer_base,
        });
        true
    }

    fn recipe(
        &mut self,
        len: u64,
        bases: (u64, u64),
        lanes: &[Lane],
        sites: impl Fn(u64) -> (i64, i64),
    ) -> Option<Recipe> {
        if !lanes.iter().all(|lane| matches!(lane, Lane::Class { .. })) {
            return None;
        }
        let (x, y) = sites(0);
        let positions: Vec<_> = (0..len).map(sites).collect();
        let center_first = positions.iter().all(|p| p.0 == x);
        if !center_first && !positions.iter().all(|p| p.1 == y) {
            return None;
        }
        let offsets = positions
            .into_iter()
            .map(|(a, b)| if center_first { b - y } else { a - x })
            .collect();
        let labels = lanes
            .iter()
            .cycle()
            .take(len as usize)
            .map(|lane| match lane {
                Lane::Class { fwd, rev } => (*fwd, *rev),
                _ => unreachable!(),
            })
            .collect();
        Some(Recipe {
            offset: [x - bases.0 as i64, y - bases.1 as i64],
            peers: self.offsets.intern(offsets),
            labels: self.labels.intern(labels),
            center_first,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.placed.len()
    }

    pub(super) fn origins(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        self.placed.iter().flat_map(|p| {
            let peers = self.offsets.rows[p.word.peers]
                .iter()
                .map(|d| (i64::from(p.peer_base) + d) as u32);
            p.word.origins(peers, &self.labels.rows[p.word.labels])
        })
    }

    pub(super) fn regions(&self) -> Option<Regions> {
        if self.placed.len() < 2 {
            return None;
        }
        let mut globals = Vec::new();
        let mut index = HashMap::new();
        let mut site = |s: u32| {
            *index.entry(s).or_insert_with(|| {
                let id = globals.len() as u32;
                globals.push(s);
                id
            })
        };
        let mut absolute_peers = HashMap::new();
        let mut peer_sites = Vec::new();
        let mut placed = Vec::with_capacity(self.placed.len());
        for p in &self.placed {
            let center = site(p.word.center);
            let peers = *absolute_peers
                .entry((p.word.peers, p.peer_base))
                .or_insert_with(|| {
                    let id = peer_sites.len();
                    peer_sites.push(
                        self.offsets.rows[p.word.peers]
                            .iter()
                            .map(|d| site((i64::from(p.peer_base) + d) as u32))
                            .collect::<Vec<_>>(),
                    );
                    id
                });
            placed.push(Word {
                center,
                peers,
                ..p.word
            });
        }
        let mut connected = Union::new(globals.len());
        for peers in &peer_sites {
            for &p in &peers[1..] {
                connected.unite(peers[0], p);
            }
        }
        for word in &placed {
            connected.unite(word.center, peer_sites[word.peers][0]);
        }

        let mut ordered: Vec<_> = (0..globals.len()).collect();
        ordered.sort_unstable_by_key(|&id| globals[id]);
        let mut ranks = vec![(0usize, 0u32); globals.len()];
        let mut components = HashMap::new();
        let mut sites: Vec<Vec<u32>> = Vec::new();
        for &id in &ordered {
            let part = *components
                .entry(connected.find(id as u32))
                .or_insert_with(|| {
                    sites.push(Vec::new());
                    sites.len() - 1
                });
            ranks[id] = (part, sites[part].len() as u32);
            sites[part].push(globals[id]);
        }
        if sites.len() == 1 {
            return None;
        }
        let mut relative = Patterns::default();
        let peers: Vec<_> = peer_sites
            .iter()
            .map(|p| relative.intern(p.iter().map(|&id| ranks[id as usize].1).collect()))
            .collect();
        let mut programs = vec![Vec::new(); sites.len()];
        for word in placed {
            let (part, center) = ranks[word.center as usize];
            programs[part].push(Word {
                center,
                peers: peers[word.peers],
                ..word
            });
        }
        let mut shapes = Patterns::default();
        let shape_of: Vec<_> = programs
            .into_iter()
            .map(|mut program| {
                program.sort_unstable();
                shapes.intern(program)
            })
            .collect();
        if shapes.rows.len() == sites.len() {
            return None;
        }
        let rows: Vec<_> = shapes
            .rows
            .iter()
            .map(|program| {
                let mut edges: Vec<_> = program
                    .iter()
                    .flat_map(|w| {
                        w.origins(
                            relative.rows[w.peers].iter().copied(),
                            &self.labels.rows[w.labels],
                        )
                    })
                    .collect();
                edges.sort_unstable();
                let mut rows: Vec<LocalClass> = Vec::new();
                for (lo, hi, link) in edges {
                    if let Some(last) = rows
                        .last_mut()
                        .filter(|r| (r.lo, r.hi, r.link) == (lo, hi, link))
                    {
                        last.lanes += 1;
                    } else {
                        rows.push(LocalClass {
                            lo,
                            hi,
                            link,
                            lanes: 1,
                        });
                    }
                }
                let mut starts = vec![0; rows.last().map_or(0, |r| r.lo as usize + 2)];
                for r in &rows {
                    starts[r.lo as usize + 1] += 1;
                }
                for i in 1..starts.len() {
                    starts[i] += starts[i - 1];
                }
                RegionRows { rows, starts }
            })
            .collect();
        let sources = ordered
            .into_iter()
            .map(|id| ranks[id])
            .filter(|&(part, rank)| !rows[shape_of[part]].from(rank).is_empty())
            .collect();
        Some(Regions {
            sites,
            shape_of,
            rows,
            sources,
        })
    }
}

impl Word {
    fn origins<'a>(
        self,
        peers: impl Iterator<Item = u32> + 'a,
        labels: &'a [(u32, u32)],
    ) -> impl Iterator<Item = (u32, u32, u32)> + 'a {
        peers.zip(labels).map(move |(peer, &(fwd, rev))| {
            let (x, y) = if self.center_first {
                (self.center, peer)
            } else {
                (peer, self.center)
            };
            if x <= y {
                (x, y, fwd)
            } else {
                (y, x, rev)
            }
        })
    }
}

#[derive(Debug)]
struct RegionRows {
    rows: Vec<LocalClass>,
    starts: Vec<usize>,
}

impl RegionRows {
    fn from(&self, rank: u32) -> &[LocalClass] {
        let i = rank as usize;
        self.starts
            .get(i + 1)
            .map_or(&[], |&end| &self.rows[self.starts[i]..end])
    }
}

#[derive(Debug)]
pub(super) struct Regions {
    sites: Vec<Vec<u32>>,
    shape_of: Vec<usize>,
    rows: Vec<RegionRows>,
    sources: Vec<(usize, u32)>,
}

impl Regions {
    /// Evaluate each relative source row once, in global encounter order. This
    /// preserves the first invalid link and the order of assigned chain identities.
    pub(super) fn map_regions<T, U, E>(
        &self,
        mut project: impl FnMut(LocalClass, &mut Vec<T>) -> Result<(), E>,
        finish: impl Fn(Vec<T>) -> U,
    ) -> Result<Vec<(&[u32], Arc<U>)>, E> {
        let mut shapes: Vec<_> = self
            .rows
            .iter()
            .map(|r| {
                std::iter::repeat_with(|| None)
                    .take(r.starts.len())
                    .collect::<Vec<_>>()
            })
            .collect();
        for &(part, rank) in &self.sources {
            let shape = self.shape_of[part];
            let entry = &mut shapes[shape][rank as usize];
            if entry.is_none() {
                let mut row = Vec::new();
                for &class in self.rows[shape].from(rank) {
                    project(class, &mut row)?;
                }
                *entry = Some(row);
            }
        }
        let shapes: Vec<_> = shapes
            .into_iter()
            .map(|rows| Arc::new(finish(rows.into_iter().flatten().flatten().collect())))
            .collect();
        Ok(self
            .sites
            .iter()
            .zip(&self.shape_of)
            .map(|(sites, &shape)| (sites.as_slice(), Arc::clone(&shapes[shape])))
            .collect())
    }

    pub(super) fn len(&self) -> usize {
        self.sources.len()
    }
    pub(super) fn class_count(&self) -> usize {
        self.shape_of
            .iter()
            .map(|&shape| self.rows[shape].rows.len())
            .sum()
    }
    fn source(&self, (part, rank): (usize, u32)) -> impl Iterator<Item = LocalClass> + '_ {
        let sites = &self.sites[part];
        self.rows[self.shape_of[part]]
            .from(rank)
            .iter()
            .map(move |c| LocalClass {
                lo: sites[rank as usize],
                hi: sites[c.hi as usize],
                ..*c
            })
    }
    pub(super) fn classes(&self) -> impl Iterator<Item = LocalClass> + '_ {
        self.sources.iter().flat_map(|&source| self.source(source))
    }
    pub(super) fn runs(&self) -> Vec<ClassRun> {
        self.sources
            .iter()
            .map(|&source| ClassRun {
                parts: self.source(source).map(RunPart::single).collect(),
                repeat: Vec::new(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::hop_runs::ClassRuns;

    #[test]
    fn copies_keep_direction_parallel_lanes_and_the_exceptional_label() {
        let mut words = Words::default();
        let mut expected = Vec::new();
        // Each plane has two distinct peers and a loop. Global site numbers
        // interleave, and the label at the smaller end depends on orientation.
        for (plane, center) in [100, 101, 102].into_iter().enumerate() {
            let sites = [center - 9, center, center + 10, center - 9];
            let labels = [(2, 9), (5, 4), (3, 8), (2 + u32::from(plane == 2), 9)];
            let lanes: Vec<_> = labels
                .iter()
                .map(|&(fwd, rev)| Lane::Class { fwd, rev })
                .collect();
            let a = Loc {
                base: center as u64 - 9,
                adv: 0,
                period: 4,
                phase: 0,
                pat: 7,
            };
            let b = Loc {
                base: center as u64,
                adv: 0,
                period: 1,
                phase: 0,
                pat: 8,
            };
            let tag = u32::from(plane == 2);
            assert!(words.record((tag, 4, 4), a, b, &lanes, |r| (
                i64::from(sites[r as usize]),
                i64::from(center)
            )));
            for (p, (fwd, rev)) in sites.into_iter().zip(labels) {
                let (lo, hi, link) = if p <= center {
                    (p, center, fwd)
                } else {
                    (center, p, rev)
                };
                expected.push((lo, hi, link));
            }
        }
        let regions = words.regions().unwrap();
        assert_eq!((regions.sites.len(), regions.rows.len()), (3, 2));
        let mut evaluations = 0;
        let mapped = regions
            .map_regions(
                |class, row| -> Result<(), ()> {
                    evaluations += 1;
                    row.push(class);
                    Ok(())
                },
                |rows| rows,
            )
            .unwrap();
        let mut projected = Vec::new();
        for (sites, rows) in mapped {
            projected.extend(rows.iter().map(|c| LocalClass {
                lo: 500 + sites[c.lo as usize],
                hi: 500 + sites[c.hi as usize],
                ..*c
            }));
        }
        projected.sort_unstable_by_key(|c| (c.lo, c.hi, c.link));
        assert_eq!(evaluations, 7);
        assert_eq!(
            projected,
            regions
                .classes()
                .map(|c| LocalClass {
                    lo: c.lo + 500,
                    hi: c.hi + 500,
                    ..c
                })
                .collect::<Vec<_>>()
        );
        let runs = ClassRuns::from_regions(regions);
        expected.sort_unstable();
        let actual: Vec<_> = runs
            .expand()
            .flat_map(|c| std::iter::repeat_n((c.lo, c.hi, c.link), c.lanes as usize))
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(
            runs.as_slice()
                .iter()
                .flat_map(ClassRun::expand)
                .collect::<Vec<_>>(),
            runs.expand().collect::<Vec<_>>()
        );
        assert_eq!(runs.len(), runs.as_slice().len());
    }
}
