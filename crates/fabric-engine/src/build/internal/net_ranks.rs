use super::terminal_nets::NetCoordinate;
use super::{LocalCell, TermKey};
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::sync::Arc;

type Coverage = Arc<[(u32, u64, u64)]>;

/// First-use rank preserves observable net identity. Store an inverse
/// permutation only if the authored rank order differs from coordinate order.
#[derive(Default)]
pub(super) struct NetRanks {
    points: NetPoints,
    by_coordinate: Box<[usize]>,
}

enum NetPoints {
    Packed(Box<[u64]>),
    Wide(Box<[NetCoordinate]>),
}

impl Default for NetPoints {
    fn default() -> Self {
        Self::Packed(Box::default())
    }
}

fn packed_key((class, offset): NetCoordinate) -> Option<u64> {
    Some((u64::from(class) << 32) | u64::from(u32::try_from(offset).ok()?))
}

impl NetRanks {
    fn new(points: Vec<NetCoordinate>) -> Self {
        let by_coordinate = if points.is_sorted() {
            Box::default()
        } else {
            let mut order: Vec<_> = (0..points.len()).collect();
            order.sort_unstable_by_key(|&index| points[index]);
            order.into_boxed_slice()
        };
        let points = if points.iter().all(|&point| packed_key(point).is_some()) {
            NetPoints::Packed(
                points
                    .into_iter()
                    .map(|point| packed_key(point).unwrap())
                    .collect(),
            )
        } else {
            NetPoints::Wide(points.into_boxed_slice())
        };
        Self {
            points,
            by_coordinate,
        }
    }

    pub(super) fn len(&self) -> usize {
        match &self.points {
            NetPoints::Packed(rows) => rows.len(),
            NetPoints::Wide(rows) => rows.len(),
        }
    }

    pub(super) fn point(&self, local: usize) -> Option<NetCoordinate> {
        match &self.points {
            NetPoints::Packed(rows) => {
                let key = *rows.get(local)?;
                Some(((key >> 32) as u32, u64::from(key as u32)))
            }
            NetPoints::Wide(rows) => rows.get(local).copied(),
        }
    }

    pub(super) fn rank(&self, point: NetCoordinate) -> Option<usize> {
        if !self.by_coordinate.is_empty() {
            let at = self
                .by_coordinate
                .binary_search_by_key(&point, |&rank| {
                    self.point(rank).expect("an indexed net rank")
                })
                .ok()?;
            return Some(self.by_coordinate[at]);
        }
        match &self.points {
            NetPoints::Packed(rows) => rows.binary_search(&packed_key(point)?).ok(),
            NetPoints::Wide(rows) => rows.binary_search(&point).ok(),
        }
    }

    fn storage_bytes(&self) -> usize {
        use std::mem::size_of;
        let points = match &self.points {
            NetPoints::Packed(rows) => rows.len() * size_of::<u64>(),
            NetPoints::Wide(rows) => rows.len() * size_of::<NetCoordinate>(),
        };
        points + self.by_coordinate.len() * size_of::<usize>()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Phase {
    Terminals,
    Boundary { own: usize },
}

/// A placement retains two plan IDs. Equal inherited coverage shares the
/// local rank plan, while actual forward resolution follows the true parent
/// slot and its ordered JoinPlan even when two parents bind different nets.
pub(super) struct NetRankPlans {
    by_parent_cell: HashMap<(TermKey, LocalCell), usize>,
    by_coverage: HashMap<Coverage, usize>,
    coverages: Vec<Coverage>,
    by_shape: HashMap<(TermKey, Phase, usize), usize>,
    plans: Vec<NetRanks>,
}

impl Default for NetRankPlans {
    fn default() -> Self {
        Self {
            by_parent_cell: HashMap::new(),
            by_coverage: HashMap::new(),
            coverages: vec![Arc::from([])],
            by_shape: HashMap::new(),
            plans: vec![NetRanks::default()],
        }
    }
}

impl NetRankPlans {
    pub(super) fn get(&self, plan: usize) -> &NetRanks {
        &self.plans[plan]
    }

    pub(super) fn coverage_ranges(&self, coverage: usize) -> &[(u32, u64, u64)] {
        &self.coverages[coverage]
    }

    pub(super) fn finish(&mut self) {
        self.by_parent_cell = HashMap::new();
        self.by_coverage = HashMap::new();
        self.coverages = Vec::new();
        self.by_shape = HashMap::new();
    }

    pub(super) fn coverage(
        &mut self,
        parent: TermKey,
        cell: LocalCell,
        ranges: impl FnOnce() -> Vec<(u32, u64, u64)>,
    ) -> usize {
        *self
            .by_parent_cell
            .entry((parent, cell))
            .or_insert_with(|| {
                let cover = ranges();
                if cover.is_empty() {
                    return 0;
                }
                if let Some(&index) = self.by_coverage.get(cover.as_slice()) {
                    return index;
                }
                let cover: Coverage = Arc::from(cover);
                let index = self.coverages.len();
                self.coverages.push(Arc::clone(&cover));
                self.by_coverage.insert(cover, index);
                index
            })
    }

    pub(super) fn plan(
        &mut self,
        term: TermKey,
        phase: Phase,
        coverage: usize,
        fill: impl FnOnce(&mut dyn FnMut(NetCoordinate)),
    ) -> usize {
        let plan = match self.by_shape.entry((term, phase, coverage)) {
            Entry::Occupied(entry) => return *entry.get(),
            Entry::Vacant(entry) => entry,
        };
        let coverage = &self.coverages[coverage];
        let prior = match phase {
            Phase::Terminals => &self.plans[0],
            Phase::Boundary { own } => &self.plans[own],
        };
        let mut points = Vec::new();
        let mut seen = HashSet::new();
        fill(&mut |point| {
            let until = coverage.partition_point(|&(class, lo, _)| (class, lo) <= point);
            let inherited =
                until != 0 && coverage[until - 1].0 == point.0 && coverage[until - 1].2 >= point.1;
            if !inherited && prior.rank(point).is_none() && seen.insert(point) {
                points.push(point);
            }
        });
        let id = self.plans.len();
        self.plans.push(NetRanks::new(points));
        plan.insert(id);
        id
    }

    pub(super) fn observations(&self) -> (usize, usize, usize) {
        use std::mem::size_of;
        let bytes = self.by_parent_cell.capacity() * size_of::<((TermKey, LocalCell), usize)>()
            + self.by_coverage.capacity() * size_of::<(Coverage, usize)>()
            + self.coverages.capacity() * size_of::<Coverage>()
            + self
                .coverages
                .iter()
                .map(|ranges| ranges.len() * size_of::<(u32, u64, u64)>())
                .sum::<usize>()
            + self.by_shape.capacity() * size_of::<((TermKey, Phase, usize), usize)>()
            + self.plans.capacity() * size_of::<NetRanks>()
            + self
                .plans
                .iter()
                .map(NetRanks::storage_bytes)
                .sum::<usize>();
        (
            self.plans.len() - 1,
            self.plans.iter().map(NetRanks::len).sum(),
            bytes,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_lookup_preserves_order_for_nonmonotone_and_wide_coordinates() {
        for points in [
            vec![(0, 3), (1, 0), (1, 4)],
            vec![(9, 7), (0, 3), (1, 0)],
            vec![(8, u64::from(u32::MAX) + 1), (0, 3), (1, u64::MAX)],
        ] {
            let ranks = NetRanks::new(points.clone());
            for (rank, point) in points.into_iter().enumerate() {
                assert_eq!(ranks.point(rank), Some(point));
                assert_eq!(ranks.rank(point), Some(rank));
            }
            assert_eq!(ranks.rank((5, 2)), None);
            assert_eq!(ranks.point(3), None);
        }
    }
}
