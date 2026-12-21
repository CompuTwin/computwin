use super::{role, BuildCx, End, Fact, LocalCell, Pins, TermKey};
use anyhow::Result;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

/// A consecutive range of a parent's nets entering a particular child interface.
#[derive(Clone, Copy)]
struct JoinSpan {
    wire: u64,
    parent: (u32, u64),
    cell: LocalCell,
    child: (u32, u64),
    len: u64,
}

/// The boundary joins of one term. Instance-specific net IDs are assigned during
/// replay so two parents can place the same children on different physical nets.
pub(super) struct BoundaryJoins;

pub(super) struct JoinPlan {
    spans: Vec<JoinSpan>,
    by_child: Vec<SpanIndex>,
    by_parent: Vec<SpanIndex>,
    repeated_child_writes: bool,
}

struct SpanIndex {
    rank: usize,
    // Furthest occupied offset in the prefix with the same net class and placement.
    last: u64,
}

impl Fact for BoundaryJoins {
    type Key = TermKey;
    type Value = JoinPlan;
    const NAME: &'static str = "BoundaryJoins";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<JoinPlan> {
        let ids = cx.ids();
        let pins = cx.get::<Pins>(term)?;
        let nets = &cx.design().nets.types[ids.name(term)];
        let mut spans = Vec::new();
        for (class, ends) in pins.nets.iter().enumerate() {
            let class = class as u32;
            let first = nets.atoms[nets.atoms_of(class)[0] as usize].first;
            for end in &ends.ends {
                if let End::Stub {
                    cell,
                    class: child,
                    offset,
                } = end.end
                {
                    let (component, descend) = role(cx, ids.child(term, cell))?;
                    if (component || descend) && end.len != 0 {
                        spans.push(JoinSpan {
                            wire: first + end.offset,
                            parent: (class, end.offset),
                            cell,
                            child: (child.0, offset),
                            len: end.len,
                        });
                    }
                }
            }
        }
        Ok(JoinPlan::new(spans))
    }
}

impl JoinPlan {
    fn new(spans: Vec<JoinSpan>) -> Self {
        let (by_child, repeated_child_writes) =
            span_index(&spans, |span| (span.cell.0, span.child));
        let (by_parent, _) = span_index(&spans, |span| (0, span.parent));
        Self {
            spans,
            by_child,
            by_parent,
            repeated_child_writes,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// A cell is coupled if the parent connects one of its boundary nets to
    /// another active cell or brings two of its own boundary nets together.
    /// Overlapping writes to one child coordinate can also change replay.
    pub(super) fn coupled_cells(&self) -> Option<BTreeSet<LocalCell>> {
        if self.repeated_child_writes {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut furthest = None::<(u32, u64, LocalCell)>;
        for slot in &self.by_parent {
            let span = &self.spans[slot.rank];
            let (class, start) = span.parent;
            let last = start.checked_add(span.len - 1)?;
            if let Some((prior_class, prior_last, cell)) = furthest {
                if prior_class == class && start <= prior_last {
                    seen.insert(cell);
                    seen.insert(span.cell);
                    if last <= prior_last {
                        continue;
                    }
                }
            }
            furthest = Some((class, last, span.cell));
        }
        Some(seen)
    }

    /// A checked child context can already account for joins within that
    /// child. Keep the exact number of required quotient pairs, and keep a
    /// cross-child join on the full-universe path.
    pub(super) fn contextual_coupling(
        &self,
    ) -> Option<(BTreeSet<LocalCell>, BTreeMap<LocalCell, u128>)> {
        if self.repeated_child_writes {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut within = BTreeMap::<LocalCell, u128>::new();
        let mut local_end = BTreeMap::<LocalCell, (u32, u64)>::new();
        let mut previous_class = None;
        // The furthest endpoint from each of the two furthest distinct
        // cells. Earlier active cells have already met one another.
        let mut furthest: [Option<(u64, LocalCell)>; 2] = [None, None];
        for slot in &self.by_parent {
            let span = &self.spans[slot.rank];
            let (class, start) = span.parent;
            let last = start.checked_add(span.len - 1)?;
            if previous_class != Some(class) {
                previous_class = Some(class);
                furthest = [None, None];
            }
            if let Some(&(reach, other)) = furthest
                .iter()
                .flatten()
                .find(|(_, cell)| *cell != span.cell)
            {
                if start <= reach {
                    seen.insert(other);
                    seen.insert(span.cell);
                }
            }
            if let Some((prior_class, prior_end)) = local_end.get(&span.cell).copied() {
                if prior_class == class && start <= prior_end {
                    let extra = u128::from(last.min(prior_end) - start) + 1;
                    let count = within.entry(span.cell).or_default();
                    *count = count.checked_add(extra)?;
                }
            }
            local_end
                .entry(span.cell)
                .and_modify(|prior| *prior = (*prior).max((class, last)))
                .or_insert((class, last));
            let reach = (last, span.cell);
            if let Some(prior) = furthest
                .iter_mut()
                .flatten()
                .find(|(_, cell)| *cell == span.cell)
            {
                *prior = (*prior).max(reach);
            } else if Some(reach) > furthest[1] {
                furthest[1] = Some(reach);
            }
            if furthest[0] < furthest[1] {
                furthest.swap(0, 1);
            }
        }
        Some((seen, within))
    }

    /// The stored quotient has one pair per non-representative coordinate.
    /// Check its size and the actual inverse parent image of every pair.
    pub(super) fn matches_child_partition(
        &self,
        cell: LocalCell,
        pairs: &[[(u32, u64); 2]],
        within: u128,
    ) -> bool {
        pairs.len() as u128 == within
            && pairs.iter().all(|&[point, representative]| {
                self.parent_at(cell, point)
                    .is_some_and(|parent| self.parent_at(cell, representative) == Some(parent))
            })
    }

    pub(super) fn children_at(
        &self,
        parent: (u32, u64),
        mut visit: impl FnMut(LocalCell, (u32, u64)),
    ) {
        let upper = self
            .by_parent
            .partition_point(|slot| self.spans[slot.rank].parent <= parent);
        for slot in self.by_parent[..upper].iter().rev() {
            let span = &self.spans[slot.rank];
            if span.parent.0 != parent.0 || slot.last < parent.1 {
                break;
            }
            let offset = parent.1 - span.parent.1;
            if offset < span.len {
                let child = (span.child.0, span.child.1 + offset);
                if !self.repeated_child_writes || self.parent_at(span.cell, child) == Some(parent) {
                    visit(span.cell, child);
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn from_points(points: &[(u64, (u32, u64), LocalCell, (u32, u64))]) -> Self {
        Self::new(
            points
                .iter()
                .map(|&(wire, parent, cell, child)| JoinSpan {
                    wire,
                    parent,
                    cell,
                    child,
                    len: 1,
                })
                .collect(),
        )
    }

    pub(super) fn replay(&self, mut join: impl FnMut((u32, u64), LocalCell, (u32, u64))) {
        // The old stable sort visited each wire by number, then by discovery order
        // among children touching that wire. Merge the shared ranges in that order.
        let mut queue: BinaryHeap<_> = self
            .spans
            .iter()
            .enumerate()
            .map(|(rank, span)| Reverse((span.wire, rank)))
            .collect();
        while let Some(Reverse((wire, rank))) = queue.pop() {
            let span = &self.spans[rank];
            let offset = wire - span.wire;
            let remaining = span.len - offset;
            let until_other = queue.peek().map_or(remaining, |Reverse((next, other))| {
                (next - wire).saturating_add(u64::from(rank < *other))
            });
            let count = remaining.min(until_other);
            for k in offset..offset + count {
                join(
                    (span.parent.0, span.parent.1 + k),
                    span.cell,
                    (span.child.0, span.child.1 + k),
                );
            }
            if count < remaining {
                queue.push(Reverse((wire + count, rank)));
            }
        }
    }
}

fn span_index(
    spans: &[JoinSpan],
    coordinate: impl Fn(&JoinSpan) -> (u32, (u32, u64)),
) -> (Vec<SpanIndex>, bool) {
    let mut order: Vec<_> = (0..spans.len()).collect();
    order.sort_unstable_by_key(|&rank| (coordinate(&spans[rank]), rank));
    let mut previous = None;
    let mut last = 0;
    let mut overlaps = false;
    let indices = order
        .into_iter()
        .map(|rank| {
            let span = &spans[rank];
            let (cell, (class, first)) = coordinate(span);
            let key = (cell, class);
            if previous == Some(key) {
                overlaps |= first <= last;
            } else {
                previous = Some(key);
                last = 0;
            }
            last = last.max(first + (span.len - 1));
            SpanIndex { rank, last }
        })
        .collect();
    (indices, overlaps)
}

impl JoinPlan {
    /// Only which local coordinates are inherited, independent of where
    /// the placed parent actually mapped them.
    pub(super) fn coverage(&self, cell: LocalCell) -> Vec<(u32, u64, u64)> {
        let first = self
            .by_child
            .partition_point(|slot| self.spans[slot.rank].cell < cell);
        let mut coverage = Vec::<(u32, u64, u64)>::new();
        for slot in &self.by_child[first..] {
            let span = &self.spans[slot.rank];
            if span.cell != cell {
                break;
            }
            let (class, first) = span.child;
            let last = first + (span.len - 1);
            if let Some(prior) = coverage.last_mut() {
                if prior.0 == class && first <= prior.2.saturating_add(1) {
                    prior.2 = prior.2.max(last);
                    continue;
                }
            }
            coverage.push((class, first, last));
        }
        coverage
    }

    /// The same last assignment as ordered replay, including overlapping
    /// writes and the original discovery order within the same parent wire.
    pub(super) fn parent_at(&self, cell: LocalCell, child: (u32, u64)) -> Option<(u32, u64)> {
        let upper = self.by_child.partition_point(|slot| {
            let span = &self.spans[slot.rank];
            (span.cell, span.child) <= (cell, child)
        });
        let mut last = None;
        let mut coordinate = None;
        for slot in self.by_child[..upper].iter().rev() {
            let span = &self.spans[slot.rank];
            if span.cell != cell || span.child.0 != child.0 || slot.last < child.1 {
                break;
            }
            let delta = child.1 - span.child.1;
            if delta < span.len {
                let order = (span.wire + delta, slot.rank);
                if last.is_none_or(|previous| order > previous) {
                    last = Some(order);
                    coordinate = Some((span.parent.0, span.parent.1 + delta));
                }
            }
        }
        coordinate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disjoint_active_boundary_coordinates_can_share_a_child_owner() {
        let spans = [
            (1, (0, 1), LocalCell(0), (0, 0)),
            (2, (0, 2), LocalCell(0), (0, 2)),
            (3, (0, 2), LocalCell(1), (0, 0)),
            (4, (0, 3), LocalCell(2), (0, 0)),
            (5, (0, 3), LocalCell(2), (0, 1)),
            (6, (1, 1), LocalCell(3), (0, 0)),
        ];
        let joined = JoinPlan::from_points(&spans);
        assert_eq!(
            joined.coupled_cells(),
            Some(BTreeSet::from([LocalCell(0), LocalCell(1), LocalCell(2)])),
        );
        assert_eq!(
            joined.contextual_coupling(),
            Some((
                BTreeSet::from([LocalCell(0), LocalCell(1)]),
                BTreeMap::from([(LocalCell(2), 1)]),
            )),
        );
        assert!(joined.matches_child_partition(LocalCell(2), &[[(0, 1), (0, 0)]], 1));
        assert!(!joined.matches_child_partition(LocalCell(2), &[], 1));
        assert!(!joined.matches_child_partition(LocalCell(0), &[[(0, 2), (0, 0)]], 1));
        let mut ambiguous = spans.to_vec();
        ambiguous.push((7, (1, 2), LocalCell(3), (0, 0)));
        let ambiguous = JoinPlan::from_points(&ambiguous);
        assert_eq!(ambiguous.coupled_cells(), None);
        assert_eq!(ambiguous.contextual_coupling(), None);
    }

    #[test]
    fn overlapping_boundary_ranges_preserve_the_original_wire_order() {
        let spans = [(5, 7), (3, 4), (6, 7), (10, 5), (1, 1), (3, 8)];
        let spans = spans
            .into_iter()
            .enumerate()
            .map(|(rank, (wire, len))| JoinSpan {
                wire,
                parent: (rank as u32, 20),
                cell: LocalCell(3 - rank as u32 / 2),
                child: (0, 10),
                len,
            })
            .collect::<Vec<_>>();
        let mut expanded = Vec::new();
        for span in &spans {
            for k in 0..span.len {
                expanded.push((
                    span.wire + k,
                    (span.parent.0, 20 + k),
                    span.cell,
                    (0, 10 + k),
                ));
            }
        }
        expanded.sort_by_key(|row| row.0);
        let expected: Vec<_> = expanded
            .into_iter()
            .map(|(_, from, cell, to)| (from, cell, to))
            .collect();
        let mut actual = Vec::new();
        JoinPlan::new(spans).replay(|from, cell, to| actual.push((from, cell, to)));
        assert_eq!(actual, expected);
    }

    #[test]
    fn borrowed_child_spans_choose_the_last_replayed_parent_wire() {
        use std::collections::BTreeMap;

        let spans = [
            (12, 0, 0, 10, 2),
            (7, 0, 0, 10, 5),
            (12, 0, 0, 10, 1),
            (0, 0, 0, 0, 18),
            (18, 0, 0, 11, 1),
            (13, 0, 1, 10, 4),
            (9, 1, 0, 10, 4),
            (1, 2, 2, u64::MAX, 1),
        ]
        .into_iter()
        .enumerate()
        .map(|(rank, (wire, cell, class, offset, len))| JoinSpan {
            wire,
            parent: (rank as u32, 20),
            cell: LocalCell(cell),
            child: (class, offset),
            len,
        })
        .collect::<Vec<_>>();
        let mut expanded = Vec::new();
        for span in &spans {
            for k in 0..span.len {
                expanded.push((
                    span.wire + k,
                    span.cell,
                    (span.child.0, span.child.1 + k),
                    (span.parent.0, span.parent.1 + k),
                ));
            }
        }
        expanded.sort_by_key(|entry| entry.0);
        let expected: BTreeMap<_, _> = expanded
            .into_iter()
            .map(|(_, cell, child, parent)| ((cell, child), parent))
            .collect();
        let plan = JoinPlan::new(spans);
        assert_eq!(
            plan.parent_at(LocalCell(2), (2, u64::MAX)),
            expected.get(&(LocalCell(2), (2, u64::MAX))).copied()
        );
        for cell in [LocalCell(0), LocalCell(1), LocalCell(2)] {
            for class in 0..3 {
                for offset in 0..20 {
                    let point = (class, offset);
                    assert_eq!(
                        plan.parent_at(cell, point),
                        expected.get(&(cell, point)).copied(),
                        "last parent wire for {cell:?}, {point:?}"
                    );
                }
            }
        }
    }
}
